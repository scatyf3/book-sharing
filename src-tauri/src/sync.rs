//! P2P sync of notes between friends (M3).
//!
//! Transport: iroh (QUIC, hole punching, relay fallback). Each device's
//! identity is its iroh endpoint key; the hex public key is the reader id and,
//! in z-base32, the share code. iroh authenticates the peer's key on every
//! connection, so the remote id is trustworthy.
//!
//! Protocol (one bidirectional stream, frames = u32 BE length + JSON):
//!
//! ```text
//! initiator                         acceptor
//!   Hello{name, books}      ──▶
//!                           ◀──     Welcome{name, books, rows}  | Rejected{reason}
//!   Rows{rows}              ──▶
//!                           ◀──     Ack
//! ```
//!
//! Rules that keep it safe and convergent:
//! - Only friends are served; an unknown peer becomes a pending request.
//! - Each side sends only rows its own user authored, for books both have,
//!   and accepts only rows authored by the authenticated peer. Nothing is
//!   relayed on behalf of third parties.
//! - Rows merge last-writer-wins (see `db::merge`), so syncing is idempotent
//!   and order-independent.

use crate::db::{self, Annotation, Book, Like, MergeStats, Person, Reply};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const ALPN: &[u8] = b"book-sharing/sync/1";
const MAX_FRAME: usize = 32 << 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogBook {
    pub id: String,
    pub title: String,
    pub author: String,
}

/// The sender's own rows for one of the sender's books.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookRows {
    pub book_id: String,
    pub annotations: Vec<Annotation>,
    pub replies: Vec<Reply>,
    pub likes: Vec<Like>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Message {
    Hello { name: String, name_updated_at: i64, books: Vec<CatalogBook> },
    Welcome { name: String, name_updated_at: i64, books: Vec<CatalogBook>, rows: Vec<BookRows> },
    Rejected { reason: String },
    Rows { rows: Vec<BookRows> },
    Ack,
}

/// What one sync session changed locally.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionResult {
    pub stats: MergeStats,
    /// Local books whose notes changed.
    pub books: Vec<String>,
    /// Set when the peer did not accept us (yet).
    pub rejected: Option<String>,
}

// ---- framing ----------------------------------------------------------------

pub async fn write_msg<W: AsyncWrite + Unpin>(w: &mut W, msg: &Message) -> anyhow::Result<()> {
    let bytes = serde_json::to_vec(msg)?;
    anyhow::ensure!(bytes.len() <= MAX_FRAME, "message too large");
    w.write_all(&(bytes.len() as u32).to_be_bytes()).await?;
    w.write_all(&bytes).await?;
    w.flush().await?;
    Ok(())
}

pub async fn read_msg<R: AsyncRead + Unpin>(r: &mut R) -> anyhow::Result<Message> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).await?;
    let len = u32::from_be_bytes(len) as usize;
    anyhow::ensure!(len <= MAX_FRAME, "peer sent an oversized message");
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).await?;
    Ok(serde_json::from_slice(&buf)?)
}

// ---- book matching ----------------------------------------------------------

fn norm(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect()
}

/// The local book a peer's book corresponds to: the same file, or failing
/// that a unique book with the same title (and author, when both know it).
pub fn match_book<'a>(local: &'a [Book], peer: &CatalogBook) -> Option<&'a Book> {
    if let Some(b) = local.iter().find(|b| b.id == peer.id) {
        return Some(b);
    }
    let title = norm(&peer.title);
    if title.is_empty() {
        return None;
    }
    let mut hits = local.iter().filter(|b| {
        norm(&b.title) == title
            && (b.author.is_empty() || peer.author.is_empty() || norm(&b.author) == norm(&peer.author))
    });
    let first = hits.next()?;
    hits.next().is_none().then_some(first)
}

// ---- session logic (transport independent) ---------------------------------

/// Local state a session needs; shared with the rest of the app.
#[derive(Clone)]
pub struct Local {
    pub db: Arc<Mutex<Connection>>,
    pub me_id: String,
    pub now: fn() -> i64,
}

impl Local {
    fn lock(&self) -> anyhow::Result<std::sync::MutexGuard<'_, Connection>> {
        self.db.lock().map_err(|_| anyhow::anyhow!("database lock poisoned"))
    }

    fn me_and_catalog(&self) -> anyhow::Result<(Person, Vec<Book>)> {
        let db = self.lock()?;
        let me = db::get_person(&db, &self.me_id)?.ok_or_else(|| anyhow::anyhow!("no local user"))?;
        Ok((me, db::list_books(&db)?))
    }

    /// My own rows for every local book the peer also has.
    fn rows_for(&self, local: &[Book], peer_books: &[CatalogBook]) -> anyhow::Result<Vec<BookRows>> {
        let db = self.lock()?;
        let wanted: BTreeSet<&str> = peer_books
            .iter()
            .filter_map(|pb| match_book(local, pb).map(|b| b.id.as_str()))
            .collect();
        let mut out = Vec::new();
        for book_id in wanted {
            let (annotations, replies, likes) = db::own_rows(&db, book_id, &self.me_id)?;
            if annotations.is_empty() && replies.is_empty() && likes.is_empty() {
                continue;
            }
            out.push(BookRows { book_id: book_id.into(), annotations, replies, likes });
        }
        Ok(out)
    }

    /// Merge rows a peer sent, keeping only what that peer authored.
    fn merge_from(
        &self,
        peer: &Person,
        peer_books: &[CatalogBook],
        rows: Vec<BookRows>,
        result: &mut SessionResult,
    ) -> anyhow::Result<()> {
        let mut db = self.lock()?;
        let local = db::list_books(&db)?;
        let tx = db.transaction()?;
        result.stats.people += db::upsert_person(&tx, peer)?;
        for br in rows {
            // The peer may only send books it announced.
            let Some(pb) = peer_books.iter().find(|b| b.id == br.book_id) else { continue };
            let Some(book) = match_book(&local, pb) else { continue };
            let annotations: Vec<_> = br.annotations.into_iter().filter(|a| a.author_id == peer.id).collect();
            let replies: Vec<_> = br.replies.into_iter().filter(|r| r.author_id == peer.id).collect();
            let likes: Vec<_> = br.likes.into_iter().filter(|l| l.author_id == peer.id).collect();
            let s = db::merge(&tx, &book.id, &self.me_id, &[], &annotations, &replies, &likes)?;
            if s.annotations + s.replies + s.likes > 0 && !result.books.contains(&book.id) {
                result.books.push(book.id.clone());
            }
            result.stats.annotations += s.annotations;
            result.stats.replies += s.replies;
            result.stats.likes += s.likes;
        }
        tx.commit()?;
        Ok(())
    }
}

fn catalog(books: &[Book]) -> Vec<CatalogBook> {
    books
        .iter()
        .map(|b| CatalogBook { id: b.id.clone(), title: b.title.clone(), author: b.author.clone() })
        .collect()
}

/// Run the initiator side against an already authenticated peer.
pub async fn initiate<R, W>(local: &Local, peer_id: &str, recv: &mut R, send: &mut W) -> anyhow::Result<SessionResult>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let (me, books) = local.me_and_catalog()?;
    write_msg(send, &Message::Hello { name: me.name, name_updated_at: me.updated_at, books: catalog(&books) }).await?;
    let mut result = SessionResult::default();
    match read_msg(recv).await? {
        Message::Welcome { name, name_updated_at, books: peer_books, rows } => {
            let peer = Person { id: peer_id.into(), name, updated_at: name_updated_at };
            local.merge_from(&peer, &peer_books, rows, &mut result)?;
            let mine = local.rows_for(&books, &peer_books)?;
            write_msg(send, &Message::Rows { rows: mine }).await?;
            match read_msg(recv).await? {
                Message::Ack => Ok(result),
                other => anyhow::bail!("unexpected message: {other:?}"),
            }
        }
        Message::Rejected { reason } => {
            result.rejected = Some(reason);
            Ok(result)
        }
        other => anyhow::bail!("unexpected message: {other:?}"),
    }
}

/// Run the acceptor side for an authenticated peer.
pub async fn respond<R, W>(local: &Local, peer_id: &str, recv: &mut R, send: &mut W) -> anyhow::Result<SessionResult>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let Message::Hello { name, name_updated_at, books: peer_books } = read_msg(recv).await? else {
        anyhow::bail!("expected hello");
    };
    let mut result = SessionResult::default();
    let status = {
        let db = local.lock()?;
        let status = db::friend_status(&db, peer_id)?;
        if status.is_none() {
            // A stranger with our share code: remember the request, sync nothing.
            db::set_friend(&db, peer_id, "pending", None, (local.now)())?;
            db::upsert_person(&db, &Person { id: peer_id.into(), name: name.clone(), updated_at: name_updated_at })?;
        }
        status
    };
    if status.as_deref() != Some("friend") {
        let reason = if status.as_deref() == Some("blocked") { "blocked" } else { "pending" };
        write_msg(send, &Message::Rejected { reason: reason.into() }).await?;
        result.rejected = Some(reason.into());
        return Ok(result);
    }
    let (me, books) = local.me_and_catalog()?;
    let rows = local.rows_for(&books, &peer_books)?;
    write_msg(send, &Message::Welcome { name: me.name, name_updated_at: me.updated_at, books: catalog(&books), rows }).await?;
    let Message::Rows { rows } = read_msg(recv).await? else {
        anyhow::bail!("expected rows");
    };
    let peer = Person { id: peer_id.into(), name, updated_at: name_updated_at };
    local.merge_from(&peer, &peer_books, rows, &mut result)?;
    write_msg(send, &Message::Ack).await?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> i64 {
        1_000
    }

    fn device(me: &str, name: &str) -> Local {
        let mut conn = Connection::open_in_memory().unwrap();
        db::migrate(&mut conn).unwrap();
        db::ensure_me(&conn, me, 1).unwrap();
        db::rename_person(&conn, me, name, 2).unwrap();
        Local { db: Arc::new(Mutex::new(conn)), me_id: me.into(), now }
    }

    fn add_book(d: &Local, id: &str, title: &str) {
        let db = d.db.lock().unwrap();
        db::insert_book(&db, &Book {
            id: id.into(), format: "epub".into(), title: title.into(), author: "作者".into(),
            file_name: "x.epub".into(), added_at: 1, opened_at: None, location: None, progress: 0.0, has_cover: false,
        })
        .unwrap();
    }

    fn annotate(d: &Local, book: &str, id: &str, author: &str, note: &str) {
        let db = d.db.lock().unwrap();
        db::upsert_annotation(&db, &Annotation {
            id: id.into(), book_id: book.into(), author_id: author.into(),
            anchor: serde_json::json!({"kind": "epub", "cfi": "epubcfi(/6/2!/4/2,/1:0,/1:2)"}),
            anchor_book: book.into(), quote: "读书".into(), prefix: "".into(), suffix: "".into(),
            color: "yellow".into(), note: note.into(), created_at: 1, updated_at: 5, deleted: false,
        })
        .unwrap();
    }

    fn befriend(d: &Local, peer: &str) {
        db::set_friend(&d.db.lock().unwrap(), peer, "friend", None, 1).unwrap();
    }

    async fn session(a: &Local, a_id: &str, b: &Local, b_id: &str) -> (SessionResult, SessionResult) {
        let (a_io, b_io) = tokio::io::duplex(1 << 16);
        let (mut a_r, mut a_w) = tokio::io::split(a_io);
        let (mut b_r, mut b_w) = tokio::io::split(b_io);
        let (ra, rb) = tokio::join!(initiate(a, b_id, &mut a_r, &mut a_w), respond(b, a_id, &mut b_r, &mut b_w));
        (ra.unwrap(), rb.unwrap())
    }

    fn notes(d: &Local, book: &str) -> Vec<(String, String)> {
        let db = d.db.lock().unwrap();
        db::list_annotations(&db, book, false).unwrap().into_iter().map(|a| (a.author_id, a.note)).collect()
    }

    #[test]
    fn matches_same_file_or_unique_title() {
        let mk = |id: &str, t: &str, a: &str| Book {
            id: id.into(), format: "epub".into(), title: t.into(), author: a.into(), file_name: "".into(),
            added_at: 0, opened_at: None, location: None, progress: 0.0, has_cover: false,
        };
        let local = vec![mk("h1", "测试 之书", "甲"), mk("h2", "另一本", ""), mk("h3", "重名", ""), mk("h4", "重名", "")];
        let cb = |id: &str, t: &str, a: &str| CatalogBook { id: id.into(), title: t.into(), author: a.into() };
        assert_eq!(match_book(&local, &cb("h2", "whatever", "")).unwrap().id, "h2");
        assert_eq!(match_book(&local, &cb("zz", "测试之书", "甲")).unwrap().id, "h1");
        assert!(match_book(&local, &cb("zz", "测试之书", "乙")).is_none(), "author conflict");
        assert!(match_book(&local, &cb("zz", "重名", "")).is_none(), "ambiguous title");
    }

    #[tokio::test]
    async fn stranger_becomes_pending_and_gets_nothing() {
        let (a, b) = (device("A", "小A"), device("B", "小B"));
        add_book(&a, "fileA", "测试之书");
        add_book(&b, "fileB", "测试之书");
        annotate(&b, "fileB", "b1", "B", "B 的批注");
        befriend(&a, "B"); // A added B, B has not accepted yet
        let (ra, rb) = session(&a, "A", &b, "B").await;
        assert_eq!(ra.rejected.as_deref(), Some("pending"));
        assert_eq!(rb.rejected.as_deref(), Some("pending"));
        assert!(notes(&a, "fileA").is_empty());
        let friends = db::list_friends(&b.db.lock().unwrap()).unwrap();
        assert_eq!((friends[0].id.as_str(), friends[0].status.as_str(), friends[0].name.as_str()), ("A", "pending", "小A"));
    }

    #[tokio::test]
    async fn friends_exchange_own_notes_both_ways_across_different_files() {
        let (a, b) = (device("A", "小A"), device("B", "小B"));
        add_book(&a, "fileA", "测试之书");
        add_book(&b, "fileB", "测试之书");
        add_book(&b, "onlyB", "只有B有的书");
        annotate(&a, "fileA", "a1", "A", "A 的批注");
        annotate(&b, "fileB", "b1", "B", "B 的批注");
        annotate(&b, "onlyB", "b2", "B", "不该同步");
        // B also holds a row by a third person C: must not be relayed.
        annotate(&b, "fileB", "c1", "C", "C 的批注");
        befriend(&a, "B");
        befriend(&b, "A");

        let (ra, rb) = session(&a, "A", &b, "B").await;
        assert_eq!(ra.books, vec!["fileA".to_string()]);
        assert_eq!(rb.books, vec!["fileB".to_string()]);
        let mut got_a = notes(&a, "fileA");
        got_a.sort();
        assert_eq!(got_a, vec![("A".into(), "A 的批注".into()), ("B".into(), "B 的批注".into())]);
        assert!(notes(&b, "fileB").contains(&("A".into(), "A 的批注".into())));
        // Received anchors still point into the sender's file: re-anchored on open.
        let b1 = db::list_annotations(&a.db.lock().unwrap(), "fileA", false).unwrap().into_iter().find(|x| x.id == "b1").unwrap();
        assert_eq!(b1.anchor_book, "fileB");
        // Names travel with the session.
        assert_eq!(db::get_person(&a.db.lock().unwrap(), "B").unwrap().unwrap().name, "小B");

        // A second session changes nothing.
        let (ra2, rb2) = session(&a, "A", &b, "B").await;
        assert!(ra2.books.is_empty() && rb2.books.is_empty());
    }

    #[tokio::test]
    async fn forged_authors_are_dropped() {
        let (a, b) = (device("A", "小A"), device("B", "小B"));
        add_book(&a, "f", "书");
        add_book(&b, "f", "书");
        befriend(&a, "B");
        befriend(&b, "A");
        // A malicious B claims rows by A and by C over its authenticated link.
        let (a_io, b_io) = tokio::io::duplex(1 << 16);
        let (mut a_r, mut a_w) = tokio::io::split(a_io);
        let (mut b_r, mut b_w) = tokio::io::split(b_io);
        let evil = async {
            let _hello = read_msg(&mut b_r).await.unwrap();
            let forged = |id: &str, author: &str| Annotation {
                id: id.into(), book_id: "f".into(), author_id: author.into(), anchor: serde_json::json!({"kind": "none"}),
                anchor_book: "f".into(), quote: "q".into(), prefix: "".into(), suffix: "".into(), color: "yellow".into(),
                note: "forged".into(), created_at: 1, updated_at: 9, deleted: false,
            };
            let rows = vec![BookRows { book_id: "f".into(), annotations: vec![forged("x", "A"), forged("y", "C"), forged("z", "B")], ..Default::default() }];
            write_msg(&mut b_w, &Message::Welcome { name: "小B".into(), name_updated_at: 3, books: vec![CatalogBook { id: "f".into(), title: "书".into(), author: "".into() }], rows }).await.unwrap();
            let _rows = read_msg(&mut b_r).await.unwrap();
            write_msg(&mut b_w, &Message::Ack).await.unwrap();
        };
        let (res, _) = tokio::join!(initiate(&a, "B", &mut a_r, &mut a_w), evil);
        res.unwrap();
        assert_eq!(notes(&a, "f"), vec![("B".into(), "forged".into())], "only B's own row is kept");
    }
}
