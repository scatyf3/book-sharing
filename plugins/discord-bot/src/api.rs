//! Client for book-sharing's local plugin API (docs/plugin-api.md).

use anyhow::{Context, Result, anyhow};
use reqwest::StatusCode;
use serde::Deserialize;
use std::time::Duration;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Me {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Book {
    pub id: String,
    pub title: String,
    pub author: String,
    pub annotations: i64,
    pub replies: i64,
}

/// `color` "none" marks a paragraph comment (段评).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    pub book_id: String,
    pub quote: String,
    pub note: String,
    pub color: String,
    pub created_at: i64,
    pub deleted: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    pub id: String,
    pub book_id: String,
    pub text: String,
    /// The book text of the annotation replied to.
    pub quote: String,
    pub created_at: i64,
    pub deleted: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookNotes {
    pub annotations: Vec<Note>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Item {
    Annotation(Note),
    Reply(Reply),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub seq: i64,
    pub book_title: String,
    pub item: Item,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangesPage {
    pub next: i64,
    pub changes: Vec<Change>,
}

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    base: String,
    token: String,
}

/// Errors worth showing to the Discord user as they are.
pub fn friendly(e: &anyhow::Error) -> String {
    if let Some(re) = e.downcast_ref::<reqwest::Error>() {
        if re.is_connect() || re.is_timeout() {
            return "book-sharing 没在运行，或者插件接口没有开启。".into();
        }
        if re.status() == Some(StatusCode::UNAUTHORIZED) {
            return "令牌无效：请在 book-sharing 的插件页新建令牌，填进 bot 的配置。".into();
        }
    }
    format!("出错了：{e:#}")
}

impl Client {
    pub fn new(base: &str, token: &str) -> Self {
        Self {
            // Long polls wait up to 30 s on the server.
            http: reqwest::Client::builder().timeout(Duration::from_secs(45)).build().expect("http client"),
            base: base.trim_end_matches('/').to_string(),
            token: token.to_string(),
        }
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T> {
        let res = self.http.get(format!("{}{path}", self.base)).bearer_auth(&self.token).send().await?;
        let status = res.status();
        if status == StatusCode::UNAUTHORIZED {
            return Err(res.error_for_status().unwrap_err().into());
        }
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            return Err(anyhow!("{status}: {body}"));
        }
        res.json().await.with_context(|| format!("bad response from {path}"))
    }

    pub async fn me(&self) -> Result<Me> {
        self.get("/v1/me").await
    }

    pub async fn books(&self) -> Result<Vec<Book>> {
        self.get("/v1/books").await
    }

    pub async fn notes(&self, book_id: &str) -> Result<BookNotes> {
        self.get(&format!("/v1/books/{book_id}/notes")).await
    }

    /// The current cursor, for a first start.
    pub async fn cursor(&self) -> Result<i64> {
        Ok(self.get::<ChangesPage>("/v1/changes").await?.next)
    }

    pub async fn changes(&self, since: i64, wait_secs: u64) -> Result<ChangesPage> {
        self.get(&format!("/v1/changes?since={since}&wait={wait_secs}")).await
    }
}
