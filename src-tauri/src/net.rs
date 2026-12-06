//! iroh endpoint, accept loop and background sync scheduler.

use crate::db;
use crate::sync::{self, Local, SessionResult, ALPN};
use iroh::endpoint::{presets, Connection};
use iroh::protocol::{AcceptError, ProtocolHandler, Router};
use iroh::{Endpoint, EndpointId, RelayMode, RelayUrl, SecretKey};
use serde::Serialize;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::sync::{Notify, OnceCell};

const SYNC_INTERVAL: Duration = Duration::from_secs(120);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const SESSION_TIMEOUT: Duration = Duration::from_secs(60);

/// Share code: the public key in z-base32 (52 characters).
pub fn share_code(key: &SecretKey) -> String {
    key.public().to_z32()
}

/// Accepts a share code (z-base32) or a hex endpoint id; returns the hex id.
pub fn parse_share_code(code: &str) -> Result<String, String> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    let code = code.strip_prefix("bs:").unwrap_or(&code);
    EndpointId::from_z32(code)
        .or_else(|_| EndpointId::from_str(code))
        .map(|id| id.to_string())
        .map_err(|_| "分享码格式不对".to_string())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncInfo {
    pub online: bool,
    pub share_code: String,
    pub relay_url: Option<String>,
    pub syncing: bool,
}

pub struct SyncService {
    local: Local,
    secret: SecretKey,
    relay_url: Option<String>,
    endpoint: OnceCell<Endpoint>,
    router: Mutex<Option<Router>>,
    wake: Notify,
    syncing: Mutex<bool>,
    app: AppHandle,
}

impl SyncService {
    pub fn new(local: Local, secret: SecretKey, relay_url: Option<String>, app: AppHandle) -> Arc<Self> {
        Arc::new(Self {
            local,
            secret,
            relay_url,
            endpoint: OnceCell::new(),
            router: Mutex::new(None),
            wake: Notify::new(),
            syncing: Mutex::new(false),
            app,
        })
    }

    pub fn info(&self) -> SyncInfo {
        SyncInfo {
            online: self.endpoint.get().is_some(),
            share_code: share_code(&self.secret),
            relay_url: self.relay_url.clone(),
            syncing: *self.syncing.lock().unwrap_or_else(|e| e.into_inner()),
        }
    }

    /// Ask for a sync soon (after a local change, a new friend, ...).
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    pub fn start(self: &Arc<Self>) {
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(e) = this.bind().await {
                eprintln!("sync: could not start endpoint: {e:#}");
                let _ = this.app.emit("sync-status", format!("{e:#}"));
                return;
            }
            let _ = this.app.emit("friends-changed", ());
            loop {
                this.sync_all().await;
                tokio::select! {
                    _ = tokio::time::sleep(SYNC_INTERVAL) => {}
                    _ = this.wake.notified() => {
                        // Coalesce bursts of edits.
                        tokio::time::sleep(Duration::from_secs(2)).await;
                    }
                }
            }
        });
    }

    async fn bind(self: &Arc<Self>) -> anyhow::Result<()> {
        let relay_mode = match &self.relay_url {
            Some(url) => RelayMode::Custom(RelayUrl::from_str(url)?.into()),
            None => RelayMode::Default,
        };
        let endpoint = Endpoint::builder(presets::N0)
            .secret_key(self.secret.clone())
            .relay_mode(relay_mode)
            .bind()
            .await?;
        let router = Router::builder(endpoint.clone()).accept(ALPN, Handler(self.clone())).spawn();
        *self.router.lock().unwrap_or_else(|e| e.into_inner()) = Some(router);
        let _ = self.endpoint.set(endpoint);
        Ok(())
    }

    async fn sync_all(&self) {
        let Some(endpoint) = self.endpoint.get() else { return };
        let friends = {
            let Ok(db) = self.local.db.lock() else { return };
            db::list_friends(&db).unwrap_or_default()
        };
        let friends: Vec<_> = friends.into_iter().filter(|f| f.status == "friend").collect();
        if friends.is_empty() {
            return;
        }
        *self.syncing.lock().unwrap_or_else(|e| e.into_inner()) = true;
        let _ = self.app.emit("friends-changed", ());
        for f in friends {
            let outcome = self.sync_peer(endpoint, &f.id).await;
            let error = match &outcome {
                Ok(r) if r.rejected.is_some() => Some("等待对方通过好友请求".to_string()),
                Ok(_) => None,
                Err(e) => Some(friendly_error(e)),
            };
            if let Ok(db) = self.local.db.lock() {
                let _ = db::record_sync(&db, &f.id, (self.local.now)(), error.as_deref());
            }
            if let Ok(r) = outcome {
                self.announce(&r);
            }
        }
        *self.syncing.lock().unwrap_or_else(|e| e.into_inner()) = false;
        let _ = self.app.emit("friends-changed", ());
    }

    async fn sync_peer(&self, endpoint: &Endpoint, peer: &str) -> anyhow::Result<SessionResult> {
        let id = EndpointId::from_str(peer)?;
        let conn = tokio::time::timeout(CONNECT_TIMEOUT, endpoint.connect(id, ALPN)).await??;
        let (mut send, mut recv) = conn.open_bi().await?;
        let result = tokio::time::timeout(SESSION_TIMEOUT, sync::initiate(&self.local, peer, &mut recv, &mut send)).await??;
        let _ = send.finish();
        conn.close(0u32.into(), b"done");
        Ok(result)
    }

    fn announce(&self, r: &SessionResult) {
        if !r.books.is_empty() {
            let _ = self.app.emit("notes-changed", &r.books);
        }
    }
}

fn friendly_error(e: &anyhow::Error) -> String {
    if e.downcast_ref::<tokio::time::error::Elapsed>().is_some() {
        "连接超时，对方可能不在线".into()
    } else {
        format!("同步失败：{e}")
    }
}

/// Serves incoming sync sessions.
#[derive(Clone)]
struct Handler(Arc<SyncService>);

impl std::fmt::Debug for Handler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SyncHandler")
    }
}

impl ProtocolHandler for Handler {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let service = &self.0;
        let peer = connection.remote_id().to_string();
        let (mut send, mut recv) = connection.accept_bi().await?;
        let result = tokio::time::timeout(SESSION_TIMEOUT, sync::respond(&service.local, &peer, &mut recv, &mut send)).await;
        let _ = send.finish();
        match result {
            Ok(Ok(r)) => {
                if r.rejected.is_none()
                    && let Ok(db) = service.local.db.lock()
                {
                    let _ = db::record_sync(&db, &peer, (service.local.now)(), None);
                }
                service.announce(&r);
                let _ = service.app.emit("friends-changed", ());
            }
            Ok(Err(e)) => eprintln!("sync: session with {peer} failed: {e:#}"),
            Err(_) => eprintln!("sync: session with {peer} timed out"),
        }
        connection.closed().await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_codes_round_trip() {
        let key = SecretKey::generate();
        let code = share_code(&key);
        assert_eq!(code.len(), 52);
        assert_eq!(parse_share_code(&code).unwrap(), key.public().to_string());
        assert_eq!(parse_share_code(&format!("  bs:{code}\n")).unwrap(), key.public().to_string());
        assert_eq!(parse_share_code(&key.public().to_string()).unwrap(), key.public().to_string());
        assert!(parse_share_code("not a code").is_err());
    }
}
