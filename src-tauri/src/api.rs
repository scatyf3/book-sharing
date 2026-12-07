//! Local plugin API: a read-only HTTP interface on 127.0.0.1 for programs the
//! user runs (a Discord bot, ...). See docs/plugin-api.md.
//!
//! Only the local user's own annotations and replies are exposed. Every
//! request needs a token created in the app (`Authorization: Bearer ...`);
//! requests from web pages are refused (Host and Origin checks), so a site
//! open in a browser cannot read the API even though it is on localhost.

use crate::db;
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::watch;

pub const DEFAULT_PORT: u16 = 47130;
const MAX_WAIT_SECS: u64 = 60;
const DEFAULT_LIMIT: i64 = 100;
const MAX_LIMIT: i64 = 500;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiInfo {
    pub enabled: bool,
    pub port: u16,
    pub listening: bool,
    pub error: Option<String>,
}

#[derive(Clone)]
struct Ctx {
    db: Arc<Mutex<Connection>>,
    me_id: String,
    changed: watch::Receiver<u64>,
    now: fn() -> i64,
}

pub struct ApiService {
    ctx: Ctx,
    changed: watch::Sender<u64>,
    server: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    info: Mutex<ApiInfo>,
}

impl ApiService {
    pub fn new(db: Arc<Mutex<Connection>>, me_id: String, now: fn() -> i64) -> Arc<Self> {
        let (tx, rx) = watch::channel(0);
        Arc::new(Self {
            ctx: Ctx { db, me_id, changed: rx, now },
            changed: tx,
            server: Mutex::new(None),
            info: Mutex::new(ApiInfo { enabled: false, port: DEFAULT_PORT, listening: false, error: None }),
        })
    }

    /// Wake plugins waiting for changes.
    pub fn notify(&self) {
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
    }

    pub fn info(&self) -> ApiInfo {
        self.info.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Start, restart or stop the server to match the settings.
    pub fn apply(&self, enabled: bool, port: u16) {
        if let Some(old) = self.server.lock().unwrap_or_else(|e| e.into_inner()).take() {
            old.abort();
        }
        let mut info = ApiInfo { enabled, port, listening: false, error: None };
        if enabled {
            // Bind here, not in the task, so a busy port is reported right away.
            match std::net::TcpListener::bind(("127.0.0.1", port)).and_then(|l| l.set_nonblocking(true).map(|_| l)) {
                Ok(listener) => {
                    let app = router(self.ctx.clone());
                    let handle = tauri::async_runtime::spawn(async move {
                        match tokio::net::TcpListener::from_std(listener) {
                            Ok(l) => {
                                if let Err(e) = axum::serve(l, app).await {
                                    eprintln!("plugin api: {e}");
                                }
                            }
                            Err(e) => eprintln!("plugin api: {e}"),
                        }
                    });
                    *self.server.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
                    info.listening = true;
                }
                Err(e) => {
                    info.error = Some(if e.kind() == std::io::ErrorKind::AddrInUse {
                        format!("端口 {port} 已被占用，换一个端口试试")
                    } else {
                        e.to_string()
                    });
                }
            }
        }
        *self.info.lock().unwrap_or_else(|e| e.into_inner()) = info;
    }
}

/// A new random token, and the hash that is stored.
pub fn new_token() -> Result<(String, String), getrandom::Error> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)?;
    let token = format!("bs_{}", hex::encode(bytes));
    let hash = hash_token(&token);
    Ok((token, hash))
}

pub fn new_id() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes)?;
    Ok(hex::encode(bytes))
}

fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

// ---- HTTP ---------------------------------------------------------------------

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

impl<E: std::fmt::Display> From<E> for ApiError {
    fn from(e: E) -> Self {
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    }
}

type ApiResult<T> = Result<Json<T>, ApiError>;

fn router(ctx: Ctx) -> Router {
    Router::new()
        .route("/v1/me", get(me))
        .route("/v1/books", get(books))
        .route("/v1/books/{id}/notes", get(book_notes))
        .route("/v1/changes", get(changes))
        .route_layer(middleware::from_fn_with_state(ctx.clone(), guard))
        .with_state(ctx)
}

fn host_allowed(host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.rsplit_once(':').map_or(host, |(h, _)| h),
    };
    matches!(name.to_ascii_lowercase().as_str(), "127.0.0.1" | "localhost" | "::1" | "host.docker.internal")
}

/// Refuse browsers (DNS rebinding via Host, cross-site fetches via Origin),
/// then require a valid token.
async fn guard(State(ctx): State<Ctx>, req: Request, next: Next) -> Result<Response, ApiError> {
    let headers = req.headers();
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    if !host_allowed(host) || headers.contains_key(header::ORIGIN) {
        return Err(ApiError(StatusCode::FORBIDDEN, "只接受本机程序的请求".into()));
    }
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(str::trim)
        .unwrap_or("");
    let ok = !token.is_empty() && {
        let db = ctx.db.lock().map_err(|e| ApiError::from(e.to_string()))?;
        db::use_token(&db, &hash_token(token), (ctx.now)())?
    };
    if !ok {
        return Err(ApiError(StatusCode::UNAUTHORIZED, "令牌无效，请在 book-sharing 的插件页新建一个".into()));
    }
    Ok(next.run(req).await)
}

fn lock(ctx: &Ctx) -> Result<std::sync::MutexGuard<'_, Connection>, ApiError> {
    ctx.db.lock().map_err(|e| ApiError::from(e.to_string()))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Me {
    id: String,
    name: String,
}

async fn me(State(ctx): State<Ctx>) -> ApiResult<Me> {
    let db = lock(&ctx)?;
    let p = db::get_person(&db, &ctx.me_id)?.ok_or_else(|| ApiError::from("找不到本机用户"))?;
    Ok(Json(Me { id: p.id, name: p.name }))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BookInfo {
    id: String,
    title: String,
    author: String,
    format: String,
    annotations: i64,
    replies: i64,
}

async fn books(State(ctx): State<Ctx>) -> ApiResult<Vec<BookInfo>> {
    let db = lock(&ctx)?;
    let counts = db::my_note_counts(&db, &ctx.me_id)?;
    let books = db::list_books(&db)?
        .into_iter()
        .map(|b| {
            let (annotations, replies) = counts.get(&b.id).copied().unwrap_or((0, 0));
            BookInfo { id: b.id, title: b.title, author: b.author, format: b.format, annotations, replies }
        })
        .collect();
    Ok(Json(books))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BookNotes {
    book: BookInfo,
    annotations: Vec<db::NoteView>,
    replies: Vec<db::ReplyView>,
}

async fn book_notes(State(ctx): State<Ctx>, Path(id): Path<String>) -> ApiResult<BookNotes> {
    let db = lock(&ctx)?;
    let b = db::get_book(&db, &id)?.ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "书不存在".into()))?;
    let (annotations, replies) = db::my_notes(&db, &id, &ctx.me_id)?;
    let book = BookInfo {
        id: b.id,
        title: b.title,
        author: b.author,
        format: b.format,
        annotations: annotations.len() as i64,
        replies: replies.len() as i64,
    };
    Ok(Json(BookNotes { book, annotations, replies }))
}

#[derive(Deserialize)]
struct ChangesQuery {
    since: Option<i64>,
    wait: Option<u64>,
    limit: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ChangesPage {
    next: i64,
    changes: Vec<db::Change>,
}

/// Long poll. Without `since`, returns only the current cursor, so a new
/// plugin starts from now instead of replaying history.
async fn changes(State(ctx): State<Ctx>, Query(q): Query<ChangesQuery>) -> ApiResult<ChangesPage> {
    let Some(since) = q.since else {
        let next = db::latest_change(&*lock(&ctx)?)?;
        return Ok(Json(ChangesPage { next, changes: vec![] }));
    };
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(q.wait.unwrap_or(0).min(MAX_WAIT_SECS));
    let mut changed = ctx.changed.clone();
    loop {
        // Mark the current version seen *before* reading, so a write that
        // lands after the read always wakes us.
        changed.borrow_and_update();
        let (changes, next) = db::changes_since(&*lock(&ctx)?, &ctx.me_id, since, limit)?;
        if !changes.is_empty() {
            return Ok(Json(ChangesPage { next, changes }));
        }
        match tokio::time::timeout_at(deadline, changed.changed()).await {
            Ok(Ok(())) => continue,
            _ => return Ok(Json(ChangesPage { next, changes })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn setup() -> (Arc<ApiService>, String) {
        let mut conn = Connection::open_in_memory().unwrap();
        db::migrate(&mut conn).unwrap();
        db::ensure_me(&conn, "me", 1).unwrap();
        let (token, hash) = new_token().unwrap();
        db::insert_token(&conn, "t", "bot", &hash, 1).unwrap();
        db::insert_book(&conn, &db::Book {
            id: "b".into(), format: "epub".into(), title: "书".into(), author: "".into(), file_name: "".into(),
            added_at: 1, opened_at: None, location: None, progress: 0.0, has_cover: false,
        }).unwrap();
        (ApiService::new(Arc::new(Mutex::new(conn)), "me".into(), || 7), token)
    }

    fn ann(id: &str, author: &str) -> db::Annotation {
        db::Annotation {
            id: id.into(), book_id: "b".into(), author_id: author.into(), anchor: serde_json::json!({}),
            anchor_book: "b".into(), quote: "原文".into(), prefix: "".into(), suffix: "".into(),
            color: "none".into(), note: "评论".into(), created_at: 1, updated_at: 1, deleted: false,
        }
    }

    async fn call(svc: &ApiService, uri: &str, token: Option<&str>, host: &str, origin: bool) -> (StatusCode, serde_json::Value) {
        let mut req = Request::get(uri).header(header::HOST, host);
        if let Some(t) = token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        if origin {
            req = req.header(header::ORIGIN, "https://evil.example");
        }
        let res = router(svc.ctx.clone()).oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
        let status = res.status();
        let body = res.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null))
    }

    #[tokio::test]
    async fn requires_a_token_and_a_local_caller() {
        let (svc, token) = setup();
        let h = "127.0.0.1:47130";
        assert_eq!(call(&svc, "/v1/me", None, h, false).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(call(&svc, "/v1/me", Some("bs_wrong"), h, false).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(call(&svc, "/v1/me", Some(&token), "evil.example", false).await.0, StatusCode::FORBIDDEN);
        assert_eq!(call(&svc, "/v1/me", Some(&token), h, true).await.0, StatusCode::FORBIDDEN);
        let (s, me) = call(&svc, "/v1/me", Some(&token), "host.docker.internal:47130", false).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(me["id"], "me");
        let used = db::list_tokens(&svc.ctx.db.lock().unwrap()).unwrap()[0].last_used_at;
        assert_eq!(used, Some(7));
    }

    #[tokio::test]
    async fn only_my_rows_are_served() {
        let (svc, token) = setup();
        {
            let db = svc.ctx.db.lock().unwrap();
            db::upsert_annotation(&db, &ann("mine", "me")).unwrap();
            db::upsert_annotation(&db, &ann("theirs", "friend")).unwrap();
        }
        let h = "localhost";
        let (_, books) = call(&svc, "/v1/books", Some(&token), h, false).await;
        assert_eq!(books[0]["annotations"], 1);
        let (_, notes) = call(&svc, "/v1/books/b/notes", Some(&token), h, false).await;
        assert_eq!(notes["annotations"].as_array().unwrap().len(), 1);
        assert_eq!(notes["annotations"][0]["id"], "mine");
        assert!(notes["annotations"][0].get("anchor").is_none());
        assert_eq!(call(&svc, "/v1/books/nope/notes", Some(&token), h, false).await.0, StatusCode::NOT_FOUND);
        let (_, page) = call(&svc, "/v1/changes?since=0", Some(&token), h, false).await;
        assert_eq!(page["changes"].as_array().unwrap().len(), 1);
        assert_eq!(page["changes"][0]["item"]["kind"], "annotation");
        assert_eq!(page["changes"][0]["bookTitle"], "书");
    }

    #[tokio::test]
    async fn long_poll_wakes_on_a_write() {
        let (svc, token) = setup();
        let (_, start) = call(&svc, "/v1/changes", Some(&token), "localhost", false).await;
        let since = start["next"].as_i64().unwrap();

        let writer = svc.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            // A friend's row wakes the poll but must not end it...
            db::upsert_annotation(&writer.ctx.db.lock().unwrap(), &ann("theirs", "friend")).unwrap();
            writer.notify();
            tokio::time::sleep(Duration::from_millis(200)).await;
            // ...my own row does.
            db::upsert_annotation(&writer.ctx.db.lock().unwrap(), &ann("mine", "me")).unwrap();
            writer.notify();
        });
        let t0 = tokio::time::Instant::now();
        let (_, page) = call(&svc, &format!("/v1/changes?since={since}&wait=10"), Some(&token), "localhost", false).await;
        assert!(t0.elapsed() < Duration::from_secs(5));
        assert_eq!(page["changes"][0]["item"]["id"], "mine");

        // Nothing new: returns empty after the wait.
        let next = page["next"].as_i64().unwrap();
        let (_, empty) = call(&svc, &format!("/v1/changes?since={next}&wait=1"), Some(&token), "localhost", false).await;
        assert!(empty["changes"].as_array().unwrap().is_empty());
        assert_eq!(empty["next"], next);
    }

    #[test]
    fn hosts() {
        assert!(host_allowed("127.0.0.1:47130"));
        assert!(host_allowed("LOCALHOST"));
        assert!(host_allowed("[::1]:80"));
        assert!(!host_allowed("127.0.0.1.evil.com"));
        assert!(!host_allowed(""));
    }
}
