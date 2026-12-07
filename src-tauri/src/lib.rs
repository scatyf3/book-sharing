mod api;
mod db;
mod net;
mod sync;

use db::{Annotation, Book, Like, MergeStats, Person, Reply};
use serde::{Deserialize, Serialize};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::ipc::{InvokeBody, Request, Response};
use tauri::{AppHandle, Manager, State};

struct AppState {
    db: Arc<Mutex<Connection>>,
    data_dir: PathBuf,
    /// The local user's id: this device's iroh public key (hex).
    me_id: String,
    sync: Arc<net::SyncService>,
    api: Arc<api::ApiService>,
}

impl AppState {
    fn books_dir(&self) -> PathBuf {
        self.data_dir.join("books")
    }
    fn covers_dir(&self) -> PathBuf {
        self.data_dir.join("covers")
    }
    fn book_path(&self, book: &Book) -> PathBuf {
        self.books_dir().join(format!("{}.{}", book.id, book.format))
    }
    /// Notes changed locally: sync soon and wake waiting plugins.
    fn changed(&self) {
        self.sync.wake();
        self.api.notify();
    }
}

type CmdResult<T> = Result<T, String>;

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn detect_format(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "epub" => Some("epub"),
        "pdf" => Some("pdf"),
        _ => None,
    }
}

/// Copy a book into the library. The file's sha256 is its id, so importing the
/// same file twice returns the existing entry.
#[tauri::command]
fn import_book(state: State<AppState>, path: String) -> CmdResult<Book> {
    let src = PathBuf::from(&path);
    let format = detect_format(&src).ok_or("只支持 .epub 和 .pdf 文件")?;
    let id = sha256_file(&src).map_err(err)?;

    let db = state.db.lock().map_err(err)?;
    if let Some(existing) = db::get_book(&db, &id).map_err(err)? {
        return Ok(existing);
    }

    let file_name = src
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("book")
        .to_string();
    let title = src
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or("未命名")
        .to_string();
    let book = Book {
        id,
        format: format.into(),
        title,
        author: String::new(),
        file_name,
        added_at: now_ms(),
        opened_at: None,
        location: None,
        progress: 0.0,
        has_cover: false,
    };
    fs::create_dir_all(state.books_dir()).map_err(err)?;
    fs::copy(&src, state.book_path(&book)).map_err(err)?;
    db::insert_book(&db, &book).map_err(err)?;
    Ok(book)
}

// ---- built-in guide with demo notes ----------------------------------------

/// The user guide (built from docs/guide.md by scripts/build-guide.mjs).
const GUIDE_EPUB: &[u8] = include_bytes!("../demo/guide.epub");

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DemoBook {
    book: Book,
    /// False if the guide was already in the library.
    created: bool,
}

/// Puts the guide into the library and, the first time, adds the demo friends
/// whose notes the frontend then merges. Demo friends (ids "demo:...") have
/// status 'demo' and are never contacted by sync.
#[tauri::command]
fn load_demo(state: State<AppState>, friends: Vec<Person>) -> CmdResult<DemoBook> {
    let id = hex::encode(Sha256::digest(GUIDE_EPUB));
    let db = state.db.lock().map_err(err)?;
    if let Some(book) = db::get_book(&db, &id).map_err(err)? {
        return Ok(DemoBook { book, created: false });
    }
    let now = now_ms();
    let book = Book {
        id,
        format: "epub".into(),
        title: "book-sharing 使用说明".into(),
        author: "book-sharing".into(),
        file_name: "book-sharing 使用说明.epub".into(),
        added_at: now,
        opened_at: None,
        location: None,
        progress: 0.0,
        has_cover: false,
    };
    fs::create_dir_all(state.books_dir()).map_err(err)?;
    fs::write(state.book_path(&book), GUIDE_EPUB).map_err(err)?;
    db::insert_book(&db, &book).map_err(err)?;
    for f in friends.iter().filter(|f| f.id.starts_with("demo:")) {
        if db::friend_status(&db, &f.id).map_err(err)?.is_none() {
            db::set_friend(&db, &f.id, "demo", Some(&f.name), now).map_err(err)?;
        }
    }
    Ok(DemoBook { book, created: true })
}

#[tauri::command]
fn list_books(state: State<AppState>) -> CmdResult<Vec<Book>> {
    let db = state.db.lock().map_err(err)?;
    db::list_books(&db).map_err(err)
}

#[tauri::command]
fn get_book(state: State<AppState>, id: String) -> CmdResult<Book> {
    let db = state.db.lock().map_err(err)?;
    db::get_book(&db, &id).map_err(err)?.ok_or_else(|| "书不存在".into())
}

/// Returns the raw file bytes (sent as a binary IPC response, not JSON).
#[tauri::command]
fn read_book_file(state: State<AppState>, id: String) -> CmdResult<Response> {
    let book = {
        let db = state.db.lock().map_err(err)?;
        db::get_book(&db, &id).map_err(err)?.ok_or("书不存在")?
    };
    let bytes = fs::read(state.book_path(&book)).map_err(err)?;
    Ok(Response::new(bytes))
}

#[tauri::command]
fn update_book_meta(state: State<AppState>, id: String, title: String, author: String) -> CmdResult<()> {
    let db = state.db.lock().map_err(err)?;
    db::update_book_meta(&db, &id, &title, &author).map_err(err)
}

/// Body: raw image bytes. Header `x-book-id` names the book.
#[tauri::command]
fn save_cover(state: State<AppState>, request: Request) -> CmdResult<()> {
    let id = request
        .headers()
        .get("x-book-id")
        .and_then(|v| v.to_str().ok())
        .ok_or("缺少 x-book-id")?
        .to_string();
    if !id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("非法的书籍 id".into());
    }
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("封面数据必须是二进制".into());
    };
    fs::create_dir_all(state.covers_dir()).map_err(err)?;
    fs::write(state.covers_dir().join(&id), bytes).map_err(err)?;
    let db = state.db.lock().map_err(err)?;
    db::set_has_cover(&db, &id).map_err(err)
}

#[tauri::command]
fn read_cover(state: State<AppState>, id: String) -> CmdResult<Response> {
    if !id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("非法的书籍 id".into());
    }
    let bytes = fs::read(state.covers_dir().join(&id)).map_err(err)?;
    Ok(Response::new(bytes))
}

#[tauri::command]
fn save_progress(state: State<AppState>, id: String, location: String, progress: f64) -> CmdResult<()> {
    let db = state.db.lock().map_err(err)?;
    db::save_progress(&db, &id, &location, progress, now_ms()).map_err(err)
}

#[tauri::command]
fn delete_book(state: State<AppState>, id: String) -> CmdResult<()> {
    let db = state.db.lock().map_err(err)?;
    if let Some(book) = db::get_book(&db, &id).map_err(err)? {
        let _ = fs::remove_file(state.book_path(&book));
        let _ = fs::remove_file(state.covers_dir().join(&book.id));
    }
    db::delete_book(&db, &id).map_err(err)
}

#[tauri::command]
fn list_annotations(state: State<AppState>, book_id: String) -> CmdResult<Vec<Annotation>> {
    let db = state.db.lock().map_err(err)?;
    db::list_annotations(&db, &book_id, false).map_err(err)
}

#[tauri::command]
fn upsert_annotation(state: State<AppState>, annotation: Annotation) -> CmdResult<()> {
    if annotation.author_id != state.me_id {
        return Err("只能修改自己的批注".into());
    }
    let db = state.db.lock().map_err(err)?;
    db::upsert_annotation(&db, &annotation).map_err(err)?;
    state.changed();
    Ok(())
}

#[tauri::command]
fn delete_annotation(state: State<AppState>, book_id: String, id: String) -> CmdResult<()> {
    let db = state.db.lock().map_err(err)?;
    if db::delete_annotation(&db, &book_id, &id, &state.me_id, now_ms()).map_err(err)? {
        state.changed();
        Ok(())
    } else {
        Err("只能删除自己的批注".into())
    }
}

// ---- identity -------------------------------------------------------------

#[tauri::command]
fn get_me(state: State<AppState>) -> CmdResult<Person> {
    let db = state.db.lock().map_err(err)?;
    db::get_person(&db, &state.me_id).map_err(err)?.ok_or_else(|| "找不到本机用户".into())
}

#[tauri::command]
fn set_my_name(state: State<AppState>, name: String) -> CmdResult<Person> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 32 {
        return Err("昵称需要 1 到 32 个字".into());
    }
    let db = state.db.lock().map_err(err)?;
    db::rename_person(&db, &state.me_id, name, now_ms()).map_err(err)?;
    state.sync.wake();
    db::get_person(&db, &state.me_id).map_err(err)?.ok_or_else(|| "找不到本机用户".into())
}

#[tauri::command]
fn list_people(state: State<AppState>) -> CmdResult<Vec<Person>> {
    let db = state.db.lock().map_err(err)?;
    db::list_people(&db).map_err(err)
}

// ---- replies & likes --------------------------------------------------------

#[tauri::command]
fn list_replies(state: State<AppState>, book_id: String) -> CmdResult<Vec<Reply>> {
    let db = state.db.lock().map_err(err)?;
    db::list_replies(&db, &book_id, false).map_err(err)
}

#[tauri::command]
fn upsert_reply(state: State<AppState>, reply: Reply) -> CmdResult<()> {
    if reply.author_id != state.me_id {
        return Err("只能修改自己的回复".into());
    }
    let db = state.db.lock().map_err(err)?;
    db::upsert_reply(&db, &reply).map_err(err)?;
    state.changed();
    Ok(())
}

#[tauri::command]
fn delete_reply(state: State<AppState>, book_id: String, id: String) -> CmdResult<()> {
    let db = state.db.lock().map_err(err)?;
    if db::delete_reply(&db, &book_id, &id, &state.me_id, now_ms()).map_err(err)? {
        state.changed();
        Ok(())
    } else {
        Err("只能删除自己的回复".into())
    }
}

#[tauri::command]
fn list_likes(state: State<AppState>, book_id: String) -> CmdResult<Vec<Like>> {
    let db = state.db.lock().map_err(err)?;
    db::list_likes(&db, &book_id, false).map_err(err)
}

#[tauri::command]
fn set_like(state: State<AppState>, target_id: String, book_id: String, liked: bool) -> CmdResult<()> {
    let db = state.db.lock().map_err(err)?;
    let like = Like {
        target_id,
        author_id: state.me_id.clone(),
        book_id,
        updated_at: now_ms(),
        deleted: !liked,
    };
    db::write_like(&db, &like, false).map_err(err)?;
    state.changed();
    Ok(())
}

/// Cache where an annotation (possibly a friend's, made in another file) sits
/// in this book's file. Local only.
#[tauri::command]
fn set_local_anchor(state: State<AppState>, book_id: String, id: String, anchor: serde_json::Value) -> CmdResult<()> {
    let db = state.db.lock().map_err(err)?;
    db::set_local_anchor(&db, &book_id, &id, &anchor).map_err(err)
}

// ---- friends & sync ---------------------------------------------------------

#[tauri::command]
fn sync_info(state: State<AppState>) -> net::SyncInfo {
    state.sync.info()
}

#[tauri::command]
fn list_friends(state: State<AppState>) -> CmdResult<Vec<db::Friend>> {
    let db = state.db.lock().map_err(err)?;
    db::list_friends(&db).map_err(err)
}

#[tauri::command]
fn add_friend(state: State<AppState>, code: String, name: Option<String>) -> CmdResult<db::Friend> {
    let id = net::parse_share_code(&code)?;
    if id == state.me_id {
        return Err("这是你自己的分享码".into());
    }
    let name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty() && n.chars().count() <= 32);
    let db = state.db.lock().map_err(err)?;
    db::set_friend(&db, &id, "friend", Some(name.as_deref().unwrap_or("新朋友")), now_ms()).map_err(err)?;
    state.sync.wake();
    db::list_friends(&db).map_err(err)?.into_iter().find(|f| f.id == id).ok_or_else(|| "添加失败".into())
}

#[tauri::command]
fn accept_friend(state: State<AppState>, id: String) -> CmdResult<()> {
    let db = state.db.lock().map_err(err)?;
    db::set_friend(&db, &id, "friend", None, now_ms()).map_err(err)?;
    state.sync.wake();
    Ok(())
}

#[tauri::command]
fn remove_friend(state: State<AppState>, id: String) -> CmdResult<()> {
    let db = state.db.lock().map_err(err)?;
    db::remove_friend(&db, &id).map_err(err)
}

#[tauri::command]
fn sync_now(state: State<AppState>) {
    state.sync.wake();
}

/// Takes effect on the next start. Empty = the default (n0) relays.
#[tauri::command]
fn set_relay_url(state: State<AppState>, url: String) -> CmdResult<()> {
    let url = url.trim();
    if !url.is_empty() && url.parse::<iroh::RelayUrl>().is_err() {
        return Err("中继地址格式不对，例如 https://relay.example.com".into());
    }
    let db = state.db.lock().map_err(err)?;
    db::set_setting(&db, "relay_url", url).map_err(err)
}

// ---- notes bundle -------------------------------------------------------------

const BUNDLE_FORMAT: &str = "book-sharing/notes";
const BUNDLE_VERSION: u32 = 1;
const MAX_BUNDLE_BYTES: u64 = 64 << 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BundleBook {
    id: String,
    format: String,
    title: String,
    author: String,
}

/// Everything known about one book's notes, tombstones included, so that
/// merging bundles in any order converges.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NotesBundle {
    format: String,
    version: u32,
    exported_at: i64,
    exported_by: Person,
    book: BundleBook,
    people: Vec<Person>,
    annotations: Vec<Annotation>,
    replies: Vec<Reply>,
    likes: Vec<Like>,
}

#[tauri::command]
fn export_notes(state: State<AppState>, book_id: String, path: String) -> CmdResult<usize> {
    let bundle = {
        let db = state.db.lock().map_err(err)?;
        let book = db::get_book(&db, &book_id).map_err(err)?.ok_or("书不存在")?;
        let annotations = db::list_annotations(&db, &book_id, true).map_err(err)?;
        let replies = db::list_replies(&db, &book_id, true).map_err(err)?;
        let likes = db::list_likes(&db, &book_id, true).map_err(err)?;
        let mut author_ids: Vec<&str> = annotations.iter().map(|a| a.author_id.as_str())
            .chain(replies.iter().map(|r| r.author_id.as_str()))
            .chain(likes.iter().map(|l| l.author_id.as_str()))
            .chain([state.me_id.as_str()])
            .collect();
        author_ids.sort();
        author_ids.dedup();
        let people = db::list_people(&db).map_err(err)?
            .into_iter()
            .filter(|p| author_ids.binary_search(&p.id.as_str()).is_ok())
            .collect();
        NotesBundle {
            format: BUNDLE_FORMAT.into(),
            version: BUNDLE_VERSION,
            exported_at: now_ms(),
            exported_by: db::get_person(&db, &state.me_id).map_err(err)?.ok_or("找不到本机用户")?,
            book: BundleBook { id: book.id, format: book.format, title: book.title, author: book.author },
            people,
            annotations,
            replies,
            likes,
        }
    };
    let count = bundle.annotations.iter().filter(|a| !a.deleted).count();
    let json = serde_json::to_vec_pretty(&bundle).map_err(err)?;
    fs::write(&path, json).map_err(err)?;
    Ok(count)
}

#[tauri::command]
fn read_notes_bundle(path: String) -> CmdResult<NotesBundle> {
    let size = fs::metadata(&path).map_err(err)?.len();
    if size > MAX_BUNDLE_BYTES {
        return Err("批注包太大".into());
    }
    let bytes = fs::read(&path).map_err(err)?;
    let bundle: NotesBundle =
        serde_json::from_slice(&bytes).map_err(|e| format!("不是有效的批注包：{e}"))?;
    if bundle.format != BUNDLE_FORMAT {
        return Err("不是 book-sharing 的批注包".into());
    }
    if bundle.version > BUNDLE_VERSION {
        return Err("批注包版本太新，请升级应用".into());
    }
    Ok(bundle)
}

/// Merge a bundle (already re-anchored by the frontend) into the local book.
#[tauri::command]
fn merge_notes(state: State<AppState>, book_id: String, bundle: NotesBundle) -> CmdResult<MergeStats> {
    let mut db = state.db.lock().map_err(err)?;
    db::get_book(&db, &book_id).map_err(err)?.ok_or("书不存在")?;
    let tx = db.transaction().map_err(err)?;
    let stats = db::merge(
        &tx, &book_id, &state.me_id, &bundle.people, &bundle.annotations, &bundle.replies, &bundle.likes,
    )
    .map_err(err)?;
    tx.commit().map_err(err)?;
    state.api.notify();
    Ok(stats)
}

// ---- plugin API -----------------------------------------------------------------

fn api_settings(conn: &Connection) -> rusqlite::Result<(bool, u16)> {
    let enabled = db::get_setting(conn, "api_enabled")?.as_deref() == Some("1");
    let port = db::get_setting(conn, "api_port")?.and_then(|p| p.parse().ok()).unwrap_or(api::DEFAULT_PORT);
    Ok((enabled, port))
}

#[tauri::command]
fn api_info(state: State<AppState>) -> api::ApiInfo {
    state.api.info()
}

#[tauri::command]
fn set_api(state: State<AppState>, enabled: bool, port: u16) -> CmdResult<api::ApiInfo> {
    if port < 1024 {
        return Err("端口需要在 1024 到 65535 之间".into());
    }
    {
        let db = state.db.lock().map_err(err)?;
        db::set_setting(&db, "api_enabled", if enabled { "1" } else { "0" }).map_err(err)?;
        db::set_setting(&db, "api_port", &port.to_string()).map_err(err)?;
    }
    state.api.apply(enabled, port);
    Ok(state.api.info())
}

#[tauri::command]
fn list_api_tokens(state: State<AppState>) -> CmdResult<Vec<db::PluginToken>> {
    let db = state.db.lock().map_err(err)?;
    db::list_tokens(&db).map_err(err)
}

/// The token itself is returned only here, once; only its hash is kept.
#[tauri::command]
fn create_api_token(state: State<AppState>, name: String) -> CmdResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 32 {
        return Err("名称需要 1 到 32 个字".into());
    }
    let (token, hash) = api::new_token().map_err(err)?;
    let db = state.db.lock().map_err(err)?;
    db::insert_token(&db, &api::new_id().map_err(err)?, name, &hash, now_ms()).map_err(err)?;
    Ok(token)
}

#[tauri::command]
fn revoke_api_token(state: State<AppState>, id: String) -> CmdResult<()> {
    let db = state.db.lock().map_err(err)?;
    db::delete_token(&db, &id).map_err(err)
}

/// The frontend says whether it came up, so a blank window on a machine we
/// cannot see (a user's Mac, a CI runner) still leaves a reason in the log.
#[tauri::command]
fn report_startup(ok: bool, detail: String) {
    if ok {
        eprintln!("[startup] ok: {detail}");
    } else {
        eprintln!("[startup] failed: {detail}");
    }
}

// ---- window & tray ----------------------------------------------------------------

/// Passed by the autostart entry: start in the tray, without a window.
const MINIMIZED_ARG: &str = "--minimized";

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    let open = MenuItem::with_id(app, "open", "打开 book-sharing", true, None::<&str>)?;
    let sync = MenuItem::with_id(app, "sync", "立即同步", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &sync, &quit])?;
    let mut tray = TrayIconBuilder::with_id("main")
        .tooltip("book-sharing")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_main(app),
            "sync" => app.state::<AppState>().sync.wake(),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// This device's iroh key, created once and kept in the database.
fn load_or_create_secret(conn: &Connection) -> Result<iroh::SecretKey, Box<dyn std::error::Error>> {
    if let Some(hex_key) = db::get_setting(conn, "secret_key")? {
        let bytes: [u8; 32] = hex::decode(hex_key)?.try_into().map_err(|_| "bad secret key")?;
        return Ok(iroh::SecretKey::from_bytes(&bytes));
    }
    let key = iroh::SecretKey::generate();
    db::set_setting(conn, "secret_key", &hex::encode(key.to_bytes()))?;
    Ok(key)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::Builder::new().args([MINIMIZED_ARG]).build())
        .setup(|app| {
            // BOOK_SHARING_DATA_DIR lets a second instance run as another reader (for testing sync).
            let data_dir = match std::env::var_os("BOOK_SHARING_DATA_DIR") {
                Some(dir) => PathBuf::from(dir),
                None => app.path().app_data_dir()?,
            };
            fs::create_dir_all(&data_dir)?;
            let conn = db::open(&data_dir.join("library.db"))?;
            let secret = load_or_create_secret(&conn)?;
            let me = db::ensure_me(&conn, &secret.public().to_string(), now_ms())?;
            let relay_url = db::get_setting(&conn, "relay_url")?.filter(|u| !u.is_empty());
            let (api_enabled, api_port) = api_settings(&conn)?;
            let db = Arc::new(Mutex::new(conn));
            let local = sync::Local { db: db.clone(), me_id: me.id.clone(), now: now_ms };
            let sync = net::SyncService::new(local, secret, relay_url, app.handle().clone());
            sync.start();
            let api = api::ApiService::new(db.clone(), me.id.clone(), now_ms);
            api.apply(api_enabled, api_port);
            app.manage(AppState { db, data_dir, me_id: me.id, sync, api });
            build_tray(app)?;
            // The window starts hidden (tauri.conf.json) so a login start stays in the tray.
            if !std::env::args().any(|a| a == MINIMIZED_ARG) {
                show_main(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // While plugins rely on the API, closing the window keeps the app in the tray.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event
                && window.state::<AppState>().api.info().enabled
            {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            import_book,
            load_demo,
            list_books,
            get_book,
            read_book_file,
            update_book_meta,
            save_cover,
            read_cover,
            save_progress,
            delete_book,
            list_annotations,
            upsert_annotation,
            delete_annotation,
            get_me,
            set_my_name,
            list_people,
            list_replies,
            upsert_reply,
            delete_reply,
            list_likes,
            set_like,
            export_notes,
            read_notes_bundle,
            merge_notes,
            set_local_anchor,
            sync_info,
            list_friends,
            add_friend,
            accept_friend,
            remove_friend,
            sync_now,
            set_relay_url,
            api_info,
            set_api,
            list_api_tokens,
            create_api_token,
            revoke_api_token,
            report_startup,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
