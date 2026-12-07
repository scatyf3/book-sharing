//! Local SQLite storage for the library, annotations, replies and likes.
//!
//! Shared rows (annotations, replies, likes, people) are never hard-deleted:
//! a deleted row keeps its id with `deleted = 1` and a fresh `updated_at`.
//! Merging two copies is then "newest `updated_at` wins" per row, which is
//! what both the notes bundle (M2) and P2P sync (M3) use.

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// v1: books + annotations (M1).
const SCHEMA_V1: &str = r#"
CREATE TABLE IF NOT EXISTS books (
    id         TEXT PRIMARY KEY,      -- sha256 of the file
    format     TEXT NOT NULL,         -- 'epub' | 'pdf'
    title      TEXT NOT NULL,
    author     TEXT NOT NULL DEFAULT '',
    file_name  TEXT NOT NULL,
    added_at   INTEGER NOT NULL,
    opened_at  INTEGER,
    location   TEXT,                  -- last reading position (CFI or page)
    progress   REAL NOT NULL DEFAULT 0,
    has_cover  INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS annotations (
    id         TEXT PRIMARY KEY,      -- uuid
    book_id    TEXT NOT NULL,
    author_id  TEXT NOT NULL DEFAULT 'local',
    anchor     TEXT NOT NULL,         -- JSON, format specific
    quote      TEXT NOT NULL,         -- selected text (W3C TextQuoteSelector.exact)
    prefix     TEXT NOT NULL DEFAULT '',
    suffix     TEXT NOT NULL DEFAULT '',
    color      TEXT NOT NULL,
    note       TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted    INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS annotations_book ON annotations(book_id);
"#;

/// v2: identity, replies, likes; anchors remember which file they were made in.
const SCHEMA_V2: &str = r#"
ALTER TABLE annotations ADD COLUMN anchor_book TEXT NOT NULL DEFAULT '';
UPDATE annotations SET anchor_book = book_id;

CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE people (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE replies (
    id            TEXT PRIMARY KEY,
    annotation_id TEXT NOT NULL,
    book_id       TEXT NOT NULL,
    author_id     TEXT NOT NULL,
    text          TEXT NOT NULL,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    deleted       INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX replies_book ON replies(book_id);

CREATE TABLE likes (
    target_id  TEXT NOT NULL,         -- annotation or reply id
    author_id  TEXT NOT NULL,
    book_id    TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted    INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (target_id, author_id)
);
CREATE INDEX likes_book ON likes(book_id);
"#;

/// v3: a shared row can live in several local books (e.g. the EPUB and the PDF
/// of one work), each with its own anchor, so keys include `book_id`.
const SCHEMA_V3: &str = r#"
CREATE TABLE annotations_v3 (
    id          TEXT NOT NULL,
    book_id     TEXT NOT NULL,
    author_id   TEXT NOT NULL,
    anchor      TEXT NOT NULL,
    anchor_book TEXT NOT NULL DEFAULT '',
    quote       TEXT NOT NULL,
    prefix      TEXT NOT NULL DEFAULT '',
    suffix      TEXT NOT NULL DEFAULT '',
    color       TEXT NOT NULL,
    note        TEXT NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    deleted     INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (book_id, id)
);
INSERT INTO annotations_v3
    SELECT id, book_id, author_id, anchor, anchor_book, quote, prefix, suffix, color, note,
           created_at, updated_at, deleted FROM annotations;
DROP TABLE annotations;
ALTER TABLE annotations_v3 RENAME TO annotations;

CREATE TABLE replies_v3 (
    id            TEXT NOT NULL,
    annotation_id TEXT NOT NULL,
    book_id       TEXT NOT NULL,
    author_id     TEXT NOT NULL,
    text          TEXT NOT NULL,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    deleted       INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (book_id, id)
);
INSERT INTO replies_v3 SELECT id, annotation_id, book_id, author_id, text, created_at, updated_at, deleted FROM replies;
DROP TABLE replies;
ALTER TABLE replies_v3 RENAME TO replies;

CREATE TABLE likes_v3 (
    target_id  TEXT NOT NULL,
    author_id  TEXT NOT NULL,
    book_id    TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted    INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (book_id, target_id, author_id)
);
INSERT INTO likes_v3 SELECT target_id, author_id, book_id, updated_at, deleted FROM likes;
DROP TABLE likes;
ALTER TABLE likes_v3 RENAME TO likes;
"#;

/// v4: friends for P2P sync. `id` is the friend's iroh endpoint id (hex).
const SCHEMA_V4: &str = r#"
CREATE TABLE friends (
    id           TEXT PRIMARY KEY,
    status       TEXT NOT NULL,         -- 'friend' | 'pending' (they asked us) | 'blocked'
    added_at     INTEGER NOT NULL,
    last_sync_at INTEGER,
    last_error   TEXT
);
"#;

/// v5: a local change log for plugins, and the plugins' access tokens.
///
/// Triggers record every real change to an annotation or a reply, whichever
/// path wrote it (commands, bundle import, sync). An upsert names every column
/// in its SET clause, so the WHEN clauses compare values; caching a local
/// anchor (`set_local_anchor`) is not a change.
const SCHEMA_V5: &str = r#"
CREATE TABLE changes (
    seq       INTEGER PRIMARY KEY AUTOINCREMENT,
    kind      TEXT NOT NULL,            -- 'annotation' | 'reply'
    book_id   TEXT NOT NULL,
    row_id    TEXT NOT NULL,
    author_id TEXT NOT NULL
);
CREATE INDEX changes_author ON changes (author_id, seq);

CREATE TRIGGER annotations_ins AFTER INSERT ON annotations BEGIN
    INSERT INTO changes (kind, book_id, row_id, author_id) VALUES ('annotation', NEW.book_id, NEW.id, NEW.author_id);
END;
CREATE TRIGGER annotations_upd AFTER UPDATE ON annotations
WHEN NEW.note IS NOT OLD.note OR NEW.color IS NOT OLD.color OR NEW.quote IS NOT OLD.quote
  OR NEW.deleted IS NOT OLD.deleted BEGIN
    INSERT INTO changes (kind, book_id, row_id, author_id) VALUES ('annotation', NEW.book_id, NEW.id, NEW.author_id);
END;
CREATE TRIGGER replies_ins AFTER INSERT ON replies BEGIN
    INSERT INTO changes (kind, book_id, row_id, author_id) VALUES ('reply', NEW.book_id, NEW.id, NEW.author_id);
END;
CREATE TRIGGER replies_upd AFTER UPDATE ON replies
WHEN NEW.text IS NOT OLD.text OR NEW.deleted IS NOT OLD.deleted BEGIN
    INSERT INTO changes (kind, book_id, row_id, author_id) VALUES ('reply', NEW.book_id, NEW.id, NEW.author_id);
END;
-- Keep roughly the last 10 000 changes.
CREATE TRIGGER changes_prune AFTER INSERT ON changes WHEN NEW.seq % 1000 = 0 BEGIN
    DELETE FROM changes WHERE seq <= NEW.seq - 10000;
END;

CREATE TABLE plugin_tokens (
    id           TEXT PRIMARY KEY,
    name         TEXT NOT NULL,
    token_hash   TEXT NOT NULL UNIQUE,  -- hex sha256 of the token; the token itself is never stored
    created_at   INTEGER NOT NULL,
    last_used_at INTEGER
);
"#;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Friend {
    pub id: String,
    pub name: String,
    pub status: String,
    pub added_at: i64,
    pub last_sync_at: Option<i64>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Book {
    pub id: String,
    pub format: String,
    pub title: String,
    pub author: String,
    pub file_name: String,
    pub added_at: i64,
    pub opened_at: Option<i64>,
    pub location: Option<String>,
    pub progress: f64,
    pub has_cover: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Annotation {
    pub id: String,
    pub book_id: String,
    pub author_id: String,
    /// Opaque to Rust: the frontend owns the anchor format.
    pub anchor: serde_json::Value,
    /// The book file (sha256) `anchor` points into. When it differs from the
    /// local file the frontend re-anchors from the quote.
    #[serde(default)]
    pub anchor_book: String,
    pub quote: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub suffix: String,
    pub color: String,
    #[serde(default)]
    pub note: String,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Person {
    pub id: String,
    pub name: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    pub id: String,
    pub annotation_id: String,
    pub book_id: String,
    pub author_id: String,
    pub text: String,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Like {
    pub target_id: String,
    pub author_id: String,
    pub book_id: String,
    pub updated_at: i64,
    #[serde(default)]
    pub deleted: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeStats {
    pub annotations: usize,
    pub replies: usize,
    pub likes: usize,
    pub people: usize,
}

pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    let mut conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA journal_mode = WAL;")?;
    migrate(&mut conn)?;
    Ok(conn)
}

pub fn migrate(conn: &mut Connection) -> rusqlite::Result<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let tx = conn.transaction()?;
    if version < 1 {
        tx.execute_batch(SCHEMA_V1)?;
    }
    if version < 2 {
        tx.execute_batch(SCHEMA_V2)?;
    }
    if version < 3 {
        tx.execute_batch(SCHEMA_V3)?;
    }
    if version < 4 {
        tx.execute_batch(SCHEMA_V4)?;
    }
    if version < 5 {
        tx.execute_batch(SCHEMA_V5)?;
    }
    tx.execute_batch("PRAGMA user_version = 5")?;
    tx.commit()
}

// ---- settings / identity ----------------------------------------------------

pub fn get_setting(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
        .optional()
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

/// The local user, identified by `id` (the iroh endpoint id, i.e. a public
/// key). If an earlier id was in use (M1 'local', M2 uuid), every row it
/// authored is re-attributed so nothing is lost.
pub fn ensure_me(conn: &Connection, id: &str, now: i64) -> rusqlite::Result<Person> {
    let previous = get_setting(conn, "me_id")?;
    if previous.as_deref() != Some(id) {
        if let Some(old) = previous.as_deref() {
            for table in ["annotations", "replies", "likes"] {
                conn.execute(&format!("UPDATE {table} SET author_id = ?1 WHERE author_id = ?2"), params![id, old])?;
            }
            conn.execute("UPDATE people SET id = ?1 WHERE id = ?2", params![id, old])?;
        }
        set_setting(conn, "me_id", id)?;
    }
    conn.execute(
        "INSERT OR IGNORE INTO people (id, name, updated_at) VALUES (?1, ?2, ?3)",
        params![id, format!("读者{}", &id[..4.min(id.len())]), now],
    )?;
    conn.execute("UPDATE annotations SET author_id = ?1 WHERE author_id = 'local'", [id])?;
    get_person(conn, id).map(|p| p.expect("me exists"))
}

// ---- friends ----------------------------------------------------------------

pub fn list_friends(conn: &Connection) -> rusqlite::Result<Vec<Friend>> {
    let mut stmt = conn.prepare(
        "SELECT f.id, COALESCE(p.name, ''), f.status, f.added_at, f.last_sync_at, f.last_error
         FROM friends f LEFT JOIN people p ON p.id = f.id ORDER BY f.added_at",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(Friend {
            id: r.get(0)?,
            name: r.get(1)?,
            status: r.get(2)?,
            added_at: r.get(3)?,
            last_sync_at: r.get(4)?,
            last_error: r.get(5)?,
        })
    })?;
    rows.collect()
}

pub fn friend_status(conn: &Connection, id: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT status FROM friends WHERE id = ?1", [id], |r| r.get(0)).optional()
}

/// Add or change a friend. `name` (if given) is only a placeholder until the
/// friend tells us their own name.
pub fn set_friend(conn: &Connection, id: &str, status: &str, name: Option<&str>, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO friends (id, status, added_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(id) DO UPDATE SET status = excluded.status",
        params![id, status, now],
    )?;
    if let Some(name) = name {
        conn.execute(
            "INSERT OR IGNORE INTO people (id, name, updated_at) VALUES (?1, ?2, 0)",
            params![id, name],
        )?;
    }
    Ok(())
}

pub fn remove_friend(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM friends WHERE id = ?1", [id])?;
    Ok(())
}

pub fn record_sync(conn: &Connection, id: &str, now: i64, error: Option<&str>) -> rusqlite::Result<()> {
    match error {
        None => conn.execute(
            "UPDATE friends SET last_sync_at = ?2, last_error = NULL WHERE id = ?1",
            params![id, now],
        )?,
        Some(e) => conn.execute("UPDATE friends SET last_error = ?2 WHERE id = ?1", params![id, e])?,
    };
    Ok(())
}

pub fn upsert_person(conn: &Connection, p: &Person) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO people (id, name, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(id) DO UPDATE SET name = excluded.name, updated_at = excluded.updated_at
         WHERE excluded.updated_at > people.updated_at",
        params![p.id, p.name, p.updated_at],
    )
}

pub fn get_person(conn: &Connection, id: &str) -> rusqlite::Result<Option<Person>> {
    conn.query_row(
        "SELECT id, name, updated_at FROM people WHERE id = ?1",
        [id],
        |r| Ok(Person { id: r.get(0)?, name: r.get(1)?, updated_at: r.get(2)? }),
    )
    .optional()
}

pub fn rename_person(conn: &Connection, id: &str, name: &str, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE people SET name = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, name, now],
    )?;
    Ok(())
}

pub fn list_people(conn: &Connection) -> rusqlite::Result<Vec<Person>> {
    let mut stmt = conn.prepare("SELECT id, name, updated_at FROM people")?;
    let rows = stmt.query_map([], |r| Ok(Person { id: r.get(0)?, name: r.get(1)?, updated_at: r.get(2)? }))?;
    rows.collect()
}

// ---- books ------------------------------------------------------------------

const BOOK_COLUMNS: &str =
    "id, format, title, author, file_name, added_at, opened_at, location, progress, has_cover";

fn book_from_row(row: &Row) -> rusqlite::Result<Book> {
    Ok(Book {
        id: row.get(0)?,
        format: row.get(1)?,
        title: row.get(2)?,
        author: row.get(3)?,
        file_name: row.get(4)?,
        added_at: row.get(5)?,
        opened_at: row.get(6)?,
        location: row.get(7)?,
        progress: row.get(8)?,
        has_cover: row.get::<_, i64>(9)? != 0,
    })
}

pub fn get_book(conn: &Connection, id: &str) -> rusqlite::Result<Option<Book>> {
    conn.query_row(
        &format!("SELECT {BOOK_COLUMNS} FROM books WHERE id = ?1"),
        [id],
        book_from_row,
    )
    .optional()
}

pub fn list_books(conn: &Connection) -> rusqlite::Result<Vec<Book>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {BOOK_COLUMNS} FROM books ORDER BY COALESCE(opened_at, added_at) DESC"
    ))?;
    let rows = stmt.query_map([], book_from_row)?;
    rows.collect()
}

pub fn insert_book(conn: &Connection, b: &Book) -> rusqlite::Result<()> {
    conn.execute(
        &format!("INSERT INTO books ({BOOK_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"),
        params![
            b.id, b.format, b.title, b.author, b.file_name, b.added_at,
            b.opened_at, b.location, b.progress, b.has_cover as i64
        ],
    )?;
    Ok(())
}

pub fn update_book_meta(conn: &Connection, id: &str, title: &str, author: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE books SET title = ?2, author = ?3 WHERE id = ?1",
        params![id, title, author],
    )?;
    Ok(())
}

pub fn set_has_cover(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    conn.execute("UPDATE books SET has_cover = 1 WHERE id = ?1", [id])?;
    Ok(())
}

pub fn save_progress(conn: &Connection, id: &str, location: &str, progress: f64, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE books SET location = ?2, progress = ?3, opened_at = ?4 WHERE id = ?1",
        params![id, location, progress, now],
    )?;
    Ok(())
}

pub fn delete_book(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    for table in ["annotations", "replies", "likes", "books"] {
        let col = if table == "books" { "id" } else { "book_id" };
        conn.execute(&format!("DELETE FROM {table} WHERE {col} = ?1"), [id])?;
    }
    Ok(())
}

// ---- annotations ------------------------------------------------------------

const ANN_COLUMNS: &str = "id, book_id, author_id, anchor, anchor_book, quote, prefix, suffix, color, note, created_at, updated_at, deleted";

fn ann_from_row(row: &Row) -> rusqlite::Result<Annotation> {
    let anchor: String = row.get(3)?;
    Ok(Annotation {
        id: row.get(0)?,
        book_id: row.get(1)?,
        author_id: row.get(2)?,
        anchor: serde_json::from_str(&anchor).unwrap_or(serde_json::Value::Null),
        anchor_book: row.get(4)?,
        quote: row.get(5)?,
        prefix: row.get(6)?,
        suffix: row.get(7)?,
        color: row.get(8)?,
        note: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
        deleted: row.get::<_, i64>(12)? != 0,
    })
}

/// `include_deleted` is for export, where tombstones must travel too.
pub fn list_annotations(conn: &Connection, book_id: &str, include_deleted: bool) -> rusqlite::Result<Vec<Annotation>> {
    let filter = if include_deleted { "" } else { "AND deleted = 0" };
    let mut stmt = conn.prepare(&format!(
        "SELECT {ANN_COLUMNS} FROM annotations WHERE book_id = ?1 {filter} ORDER BY created_at"
    ))?;
    let rows = stmt.query_map([book_id], ann_from_row)?;
    rows.collect()
}

/// Write a local edit (always wins).
pub fn upsert_annotation(conn: &Connection, a: &Annotation) -> rusqlite::Result<()> {
    write_annotation(conn, a, false).map(|_| ())
}

/// Insert, or update if `lww` is false or the incoming row is newer. An
/// existing row is never taken over by a different author.
fn write_annotation(conn: &Connection, a: &Annotation, lww: bool) -> rusqlite::Result<usize> {
    let guard = if lww { "AND excluded.updated_at > annotations.updated_at" } else { "" };
    conn.execute(
        &format!(
            "INSERT INTO annotations ({ANN_COLUMNS})
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(book_id, id) DO UPDATE SET
                anchor = excluded.anchor, anchor_book = excluded.anchor_book, quote = excluded.quote,
                prefix = excluded.prefix, suffix = excluded.suffix, color = excluded.color,
                note = excluded.note, updated_at = excluded.updated_at, deleted = excluded.deleted
             WHERE excluded.author_id = annotations.author_id {guard}"
        ),
        params![
            a.id, a.book_id, a.author_id, a.anchor.to_string(), a.anchor_book, a.quote, a.prefix,
            a.suffix, a.color, a.note, a.created_at, a.updated_at, a.deleted as i64
        ],
    )
}

/// Only the author can delete; returns whether a row was deleted.
/// Rows written by `author_id` in a book, tombstones included: what a peer
/// sends to a friend.
pub fn own_rows(conn: &Connection, book_id: &str, author_id: &str) -> rusqlite::Result<(Vec<Annotation>, Vec<Reply>, Vec<Like>)> {
    Ok((
        list_annotations(conn, book_id, true)?.into_iter().filter(|a| a.author_id == author_id).collect(),
        list_replies(conn, book_id, true)?.into_iter().filter(|r| r.author_id == author_id).collect(),
        list_likes(conn, book_id, true)?.into_iter().filter(|l| l.author_id == author_id).collect(),
    ))
}

/// Cache where a (possibly foreign) annotation sits in *this* file. Local
/// only: does not touch `updated_at`, so it never wins a merge.
pub fn set_local_anchor(conn: &Connection, book_id: &str, id: &str, anchor: &serde_json::Value) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE annotations SET anchor = ?3, anchor_book = ?1 WHERE book_id = ?1 AND id = ?2",
        params![book_id, id, anchor.to_string()],
    )?;
    Ok(())
}

pub fn delete_annotation(conn: &Connection, book_id: &str, id: &str, author_id: &str, now: i64) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        "UPDATE annotations SET deleted = 1, updated_at = ?3 WHERE book_id = ?1 AND id = ?2 AND author_id = ?4",
        params![book_id, id, now, author_id],
    )? > 0)
}

// ---- replies ----------------------------------------------------------------

const REPLY_COLUMNS: &str = "id, annotation_id, book_id, author_id, text, created_at, updated_at, deleted";

pub fn list_replies(conn: &Connection, book_id: &str, include_deleted: bool) -> rusqlite::Result<Vec<Reply>> {
    let filter = if include_deleted { "" } else { "AND deleted = 0" };
    let mut stmt = conn.prepare(&format!(
        "SELECT {REPLY_COLUMNS} FROM replies WHERE book_id = ?1 {filter} ORDER BY created_at"
    ))?;
    let rows = stmt.query_map([book_id], |r| {
        Ok(Reply {
            id: r.get(0)?,
            annotation_id: r.get(1)?,
            book_id: r.get(2)?,
            author_id: r.get(3)?,
            text: r.get(4)?,
            created_at: r.get(5)?,
            updated_at: r.get(6)?,
            deleted: r.get::<_, i64>(7)? != 0,
        })
    })?;
    rows.collect()
}

pub fn upsert_reply(conn: &Connection, r: &Reply) -> rusqlite::Result<()> {
    write_reply(conn, r, false).map(|_| ())
}

fn write_reply(conn: &Connection, r: &Reply, lww: bool) -> rusqlite::Result<usize> {
    let guard = if lww { "AND excluded.updated_at > replies.updated_at" } else { "" };
    conn.execute(
        &format!(
            "INSERT INTO replies ({REPLY_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(book_id, id) DO UPDATE SET
                text = excluded.text, updated_at = excluded.updated_at, deleted = excluded.deleted
             WHERE excluded.author_id = replies.author_id {guard}"
        ),
        params![
            r.id, r.annotation_id, r.book_id, r.author_id, r.text, r.created_at,
            r.updated_at, r.deleted as i64
        ],
    )
}

pub fn delete_reply(conn: &Connection, book_id: &str, id: &str, author_id: &str, now: i64) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        "UPDATE replies SET deleted = 1, updated_at = ?3 WHERE book_id = ?1 AND id = ?2 AND author_id = ?4",
        params![book_id, id, now, author_id],
    )? > 0)
}

// ---- likes ------------------------------------------------------------------

pub fn list_likes(conn: &Connection, book_id: &str, include_deleted: bool) -> rusqlite::Result<Vec<Like>> {
    let filter = if include_deleted { "" } else { "AND deleted = 0" };
    let mut stmt = conn.prepare(&format!(
        "SELECT target_id, author_id, book_id, updated_at, deleted FROM likes WHERE book_id = ?1 {filter}"
    ))?;
    let rows = stmt.query_map([book_id], |r| {
        Ok(Like {
            target_id: r.get(0)?,
            author_id: r.get(1)?,
            book_id: r.get(2)?,
            updated_at: r.get(3)?,
            deleted: r.get::<_, i64>(4)? != 0,
        })
    })?;
    rows.collect()
}

pub fn write_like(conn: &Connection, l: &Like, lww: bool) -> rusqlite::Result<usize> {
    let guard = if lww { "WHERE excluded.updated_at > likes.updated_at" } else { "" };
    conn.execute(
        &format!(
            "INSERT INTO likes (target_id, author_id, book_id, updated_at, deleted)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(book_id, target_id, author_id) DO UPDATE SET
                updated_at = excluded.updated_at, deleted = excluded.deleted {guard}"
        ),
        params![l.target_id, l.author_id, l.book_id, l.updated_at, l.deleted as i64],
    )
}

// ---- plugin views -----------------------------------------------------------
//
// What the local plugin API exposes. Only rows the local user wrote; never a
// friend's comment, name or likes.

/// One of my annotations, without the anchor (a frontend-internal format).
/// `color` "none" marks a paragraph comment.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NoteView {
    pub id: String,
    pub book_id: String,
    pub quote: String,
    pub note: String,
    pub color: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub deleted: bool,
}

/// One of my replies. `quote` is the book text the replied-to annotation
/// highlights, not that annotation's comment (which may be a friend's).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReplyView {
    pub id: String,
    pub annotation_id: String,
    pub book_id: String,
    pub text: String,
    pub quote: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub deleted: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ChangeItem {
    Annotation(NoteView),
    Reply(ReplyView),
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub seq: i64,
    pub book_title: String,
    pub item: ChangeItem,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginToken {
    pub id: String,
    pub name: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

const NOTE_VIEW_SQL: &str =
    "SELECT id, book_id, quote, note, color, created_at, updated_at, deleted FROM annotations";
const REPLY_VIEW_SQL: &str = "SELECT r.id, r.annotation_id, r.book_id, r.text, COALESCE(a.quote, ''),
            r.created_at, r.updated_at, r.deleted
     FROM replies r LEFT JOIN annotations a ON a.book_id = r.book_id AND a.id = r.annotation_id";

fn note_view(r: &Row) -> rusqlite::Result<NoteView> {
    Ok(NoteView {
        id: r.get(0)?,
        book_id: r.get(1)?,
        quote: r.get(2)?,
        note: r.get(3)?,
        color: r.get(4)?,
        created_at: r.get(5)?,
        updated_at: r.get(6)?,
        deleted: r.get::<_, i64>(7)? != 0,
    })
}

fn reply_view(r: &Row) -> rusqlite::Result<ReplyView> {
    Ok(ReplyView {
        id: r.get(0)?,
        annotation_id: r.get(1)?,
        book_id: r.get(2)?,
        text: r.get(3)?,
        quote: r.get(4)?,
        created_at: r.get(5)?,
        updated_at: r.get(6)?,
        deleted: r.get::<_, i64>(7)? != 0,
    })
}

/// My live annotations and replies in a book, oldest first.
pub fn my_notes(conn: &Connection, book_id: &str, me: &str) -> rusqlite::Result<(Vec<NoteView>, Vec<ReplyView>)> {
    let notes = conn
        .prepare(&format!("{NOTE_VIEW_SQL} WHERE book_id = ?1 AND author_id = ?2 AND deleted = 0 ORDER BY created_at"))?
        .query_map([book_id, me], note_view)?
        .collect::<rusqlite::Result<_>>()?;
    let replies = conn
        .prepare(&format!(
            "{REPLY_VIEW_SQL} WHERE r.book_id = ?1 AND r.author_id = ?2 AND r.deleted = 0 ORDER BY r.created_at"
        ))?
        .query_map([book_id, me], reply_view)?
        .collect::<rusqlite::Result<_>>()?;
    Ok((notes, replies))
}

/// Per book: how many live annotations and replies I wrote.
pub fn my_note_counts(conn: &Connection, me: &str) -> rusqlite::Result<std::collections::HashMap<String, (i64, i64)>> {
    let mut out = std::collections::HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT book_id, SUM(kind = 'a'), SUM(kind = 'r') FROM (
             SELECT book_id, 'a' AS kind FROM annotations WHERE author_id = ?1 AND deleted = 0
             UNION ALL
             SELECT book_id, 'r' FROM replies WHERE author_id = ?1 AND deleted = 0
         ) GROUP BY book_id",
    )?;
    let rows = stmt.query_map([me], |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?)))?;
    for row in rows {
        let (book, a, r) = row?;
        out.insert(book, (a, r));
    }
    Ok(out)
}

/// The newest change number, mine or not: where a new plugin starts reading.
pub fn latest_change(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM changes", [], |r| r.get(0))
}

/// My rows that changed after `since`, each once, in their current state
/// (deleted rows included, so a plugin can take down what it posted).
/// Returns them with the cursor to pass next time.
pub fn changes_since(conn: &Connection, me: &str, since: i64, limit: i64) -> rusqlite::Result<(Vec<Change>, i64)> {
    let mut stmt = conn.prepare(
        "SELECT MAX(c.seq), c.kind, c.book_id, c.row_id, COALESCE(b.title, '')
         FROM changes c LEFT JOIN books b ON b.id = c.book_id
         WHERE c.seq > ?1 AND c.author_id = ?2
         GROUP BY c.kind, c.book_id, c.row_id ORDER BY 1 LIMIT ?3",
    )?;
    let heads = stmt
        .query_map(params![since, me, limit], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let next = match heads.last() {
        Some(h) if heads.len() as i64 == limit => h.0,
        // Nothing of mine is left: skip over friends' changes too. This also
        // brings back a cursor from the future (say, after a reinstall).
        _ => latest_change(conn)?,
    };
    let mut out = Vec::with_capacity(heads.len());
    for (seq, kind, book_id, row_id, book_title) in heads {
        let item = if kind == "annotation" {
            conn.query_row(&format!("{NOTE_VIEW_SQL} WHERE book_id = ?1 AND id = ?2"), [&book_id, &row_id], note_view)
                .optional()?
                .map(ChangeItem::Annotation)
        } else {
            conn.query_row(&format!("{REPLY_VIEW_SQL} WHERE r.book_id = ?1 AND r.id = ?2"), [&book_id, &row_id], reply_view)
                .optional()?
                .map(ChangeItem::Reply)
        };
        // A row can be gone entirely when its book was removed.
        if let Some(item) = item {
            out.push(Change { seq, book_title, item });
        }
    }
    Ok((out, next))
}

pub fn insert_token(conn: &Connection, id: &str, name: &str, token_hash: &str, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO plugin_tokens (id, name, token_hash, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![id, name, token_hash, now],
    )?;
    Ok(())
}

pub fn list_tokens(conn: &Connection) -> rusqlite::Result<Vec<PluginToken>> {
    let mut stmt = conn.prepare("SELECT id, name, created_at, last_used_at FROM plugin_tokens ORDER BY created_at")?;
    let rows = stmt.query_map([], |r| {
        Ok(PluginToken { id: r.get(0)?, name: r.get(1)?, created_at: r.get(2)?, last_used_at: r.get(3)? })
    })?;
    rows.collect()
}

pub fn delete_token(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM plugin_tokens WHERE id = ?1", [id])?;
    Ok(())
}

/// Whether a token (by hash) is valid; records its use.
pub fn use_token(conn: &Connection, token_hash: &str, now: i64) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        "UPDATE plugin_tokens SET last_used_at = ?2 WHERE token_hash = ?1",
        params![token_hash, now],
    )? > 0)
}

// ---- bundle merge -----------------------------------------------------------

/// Merge rows from another copy of this book's notes. All rows are re-homed to
/// `book_id` (the local file); the frontend has already re-anchored them.
pub fn merge(
    tx: &Transaction,
    book_id: &str,
    me_id: &str,
    people: &[Person],
    annotations: &[Annotation],
    replies: &[Reply],
    likes: &[Like],
) -> rusqlite::Result<MergeStats> {
    let mut stats = MergeStats::default();
    for p in people.iter().filter(|p| p.id != me_id) {
        stats.people += tx.execute(
            "INSERT INTO people (id, name, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, updated_at = excluded.updated_at
             WHERE excluded.updated_at > people.updated_at",
            params![p.id, p.name, p.updated_at],
        )?;
    }
    for a in annotations {
        let a = Annotation { book_id: book_id.into(), ..a.clone() };
        stats.annotations += write_annotation(tx, &a, true)?;
    }
    for r in replies {
        let r = Reply { book_id: book_id.into(), ..r.clone() };
        stats.replies += write_reply(tx, &r, true)?;
    }
    for l in likes {
        let l = Like { book_id: book_id.into(), ..l.clone() };
        stats.likes += write_like(tx, &l, true)?;
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem() -> Connection {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        conn
    }

    fn book(id: &str) -> Book {
        Book {
            id: id.into(), format: "epub".into(), title: "T".into(), author: "A".into(),
            file_name: "t.epub".into(), added_at: 1, opened_at: None, location: None,
            progress: 0.0, has_cover: false,
        }
    }

    fn ann(id: &str, author: &str, note: &str, t: i64) -> Annotation {
        Annotation {
            id: id.into(), book_id: "b".into(), author_id: author.into(),
            anchor: serde_json::json!({"kind": "epub", "cfi": "epubcfi(/6/4!/4/2,/1:0,/1:5)"}),
            anchor_book: "b".into(), quote: "hello".into(), prefix: "".into(), suffix: " world".into(),
            color: "yellow".into(), note: note.into(), created_at: 1, updated_at: t, deleted: false,
        }
    }

    #[test]
    fn book_roundtrip_and_progress() {
        let c = mem();
        insert_book(&c, &book("b")).unwrap();
        save_progress(&c, "b", "cfi", 0.5, 10).unwrap();
        let b = get_book(&c, "b").unwrap().unwrap();
        assert_eq!(b.location.as_deref(), Some("cfi"));
        assert_eq!(b.progress, 0.5);
        assert_eq!(list_books(&c).unwrap().len(), 1);
    }

    #[test]
    fn annotation_upsert_and_soft_delete() {
        let c = mem();
        upsert_annotation(&c, &ann("a1", "me", "", 1)).unwrap();
        upsert_annotation(&c, &ann("a1", "me", "edited", 2)).unwrap();
        let list = list_annotations(&c, "b", false).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].note, "edited");
        assert_eq!(list[0].anchor["kind"], "epub");

        assert!(!delete_annotation(&c, "b", "a1", "someone-else", 3).unwrap());
        assert!(delete_annotation(&c, "b", "a1", "me", 3).unwrap());
        assert!(list_annotations(&c, "b", false).unwrap().is_empty());
        let all = list_annotations(&c, "b", true).unwrap();
        assert!(all[0].deleted, "tombstone kept for sync");
    }

    #[test]
    fn migration_from_v1_keeps_rows_and_attributes_them() {
        let mut c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA_V1).unwrap();
        c.execute_batch("PRAGMA user_version = 1").unwrap();
        c.execute(
            "INSERT INTO annotations (id, book_id, anchor, quote, color, created_at, updated_at)
             VALUES ('a1', 'b', '{}', 'q', 'yellow', 1, 1)",
            [],
        )
        .unwrap();
        migrate(&mut c).unwrap();
        let me = ensure_me(&c, "uuid-me", 5).unwrap();
        let a = &list_annotations(&c, "b", false).unwrap()[0];
        assert_eq!(a.author_id, me.id);
        assert_eq!(a.anchor_book, "b");
        // idempotent
        migrate(&mut c).unwrap();
        assert_eq!(ensure_me(&c, "uuid-me", 6).unwrap().id, me.id);

        // Switching to a key-based id re-attributes everything written before.
        let me2 = ensure_me(&c, "pubkey-hex", 7).unwrap();
        assert_eq!(me2.name, me.name, "name is kept");
        assert_eq!(list_annotations(&c, "b", false).unwrap()[0].author_id, "pubkey-hex");
    }

    #[test]
    fn merge_is_last_writer_wins_and_respects_authorship() {
        let mut c = mem();
        upsert_annotation(&c, &ann("mine", "me", "my note", 10)).unwrap();
        upsert_annotation(&c, &ann("theirs", "friend", "old", 10)).unwrap();

        let incoming = vec![
            ann("theirs", "friend", "newer", 20),     // newer: applied
            ann("mine", "friend", "hijack", 99),      // other author: ignored
            ann("fresh", "friend", "hi", 5),          // new row: inserted
            Annotation { book_id: "other-file".into(), ..ann("fresh2", "friend", "", 5) },
        ];
        let replies = vec![Reply {
            id: "r1".into(), annotation_id: "mine".into(), book_id: "other-file".into(),
            author_id: "friend".into(), text: "同感".into(), created_at: 1, updated_at: 1, deleted: false,
        }];
        let likes = vec![Like {
            target_id: "mine".into(), author_id: "friend".into(), book_id: "x".into(),
            updated_at: 3, deleted: false,
        }];
        let people = vec![
            Person { id: "friend".into(), name: "小明".into(), updated_at: 1 },
            Person { id: "me".into(), name: "spoofed".into(), updated_at: 99 },
        ];
        let tx = c.transaction().unwrap();
        let stats = merge(&tx, "b", "me", &people, &incoming, &replies, &likes).unwrap();
        tx.commit().unwrap();

        assert_eq!(stats.annotations, 3);
        assert_eq!(stats.people, 1, "own profile is never overwritten");
        let by_id = |id: &str| {
            list_annotations(&c, "b", true).unwrap().into_iter().find(|a| a.id == id).unwrap()
        };
        assert_eq!(by_id("theirs").note, "newer");
        assert_eq!(by_id("mine").note, "my note");
        assert_eq!(by_id("fresh2").book_id, "b", "rows are re-homed to the local book");
        assert_eq!(list_replies(&c, "b", false).unwrap().len(), 1);
        assert_eq!(list_likes(&c, "b", false).unwrap().len(), 1);

        // Merging the same bundle again changes nothing.
        let tx = c.transaction().unwrap();
        let again = merge(&tx, "b", "me", &people, &incoming, &replies, &likes).unwrap();
        tx.commit().unwrap();
        assert_eq!(again.annotations + again.replies + again.likes + again.people, 0);
    }

    #[test]
    fn one_bundle_can_be_merged_into_two_copies_of_a_book() {
        let mut c = mem();
        let incoming = vec![ann("shared", "friend", "hi", 5)];
        for book in ["epub-copy", "pdf-copy"] {
            let tx = c.transaction().unwrap();
            let stats = merge(&tx, book, "me", &[], &incoming, &[], &[]).unwrap();
            tx.commit().unwrap();
            assert_eq!(stats.annotations, 1, "{book}");
        }
        assert_eq!(list_annotations(&c, "epub-copy", false).unwrap().len(), 1);
        assert_eq!(list_annotations(&c, "pdf-copy", false).unwrap().len(), 1);
    }

    #[test]
    fn change_log_tracks_real_changes_of_my_rows() {
        let mut c = mem();
        insert_book(&c, &book("b")).unwrap();
        let start = latest_change(&c).unwrap();
        assert_eq!(start, 0);

        upsert_annotation(&c, &ann("a1", "me", "", 1)).unwrap();
        upsert_annotation(&c, &ann("f1", "friend", "theirs", 1)).unwrap();
        let (ch, next) = changes_since(&c, "me", start, 100).unwrap();
        assert_eq!(ch.len(), 1, "friends' rows are not exposed");
        assert_eq!(ch[0].book_title, "T");
        let ChangeItem::Annotation(n) = &ch[0].item else { panic!() };
        assert_eq!(n.id, "a1");
        assert_eq!(next, latest_change(&c).unwrap(), "cursor skips friends' changes");

        // Re-saving the same values and caching an anchor are not changes.
        upsert_annotation(&c, &ann("a1", "me", "", 1)).unwrap();
        set_local_anchor(&c, "b", "a1", &serde_json::json!({"kind": "none"})).unwrap();
        assert!(changes_since(&c, "me", next, 100).unwrap().0.is_empty());

        // Two edits and a delete show up once, in the final state.
        upsert_annotation(&c, &ann("a1", "me", "one", 2)).unwrap();
        upsert_annotation(&c, &ann("a1", "me", "two", 3)).unwrap();
        upsert_reply(&c, &Reply {
            id: "r1".into(), annotation_id: "f1".into(), book_id: "b".into(), author_id: "me".into(),
            text: "同感".into(), created_at: 4, updated_at: 4, deleted: false,
        }).unwrap();
        delete_annotation(&c, "b", "a1", "me", 5).unwrap();
        let (ch, next2) = changes_since(&c, "me", next, 100).unwrap();
        assert_eq!(ch.len(), 2);
        let ChangeItem::Reply(r) = &ch[0].item else { panic!("reply first: {ch:?}") };
        assert_eq!(r.quote, "hello", "a reply carries the book text, not the friend's comment");
        let ChangeItem::Annotation(n) = &ch[1].item else { panic!() };
        assert!(n.deleted && n.note == "two");

        // Paging: a full page hands back the last seq it returned.
        let (page, cur) = changes_since(&c, "me", next, 1).unwrap();
        assert_eq!(page.len(), 1);
        assert_eq!(cur, page[0].seq);
        assert_eq!(changes_since(&c, "me", cur, 1).unwrap().0.len(), 1);

        // Sync merges are logged too (a friend's row here, so it stays hidden).
        let tx = c.transaction().unwrap();
        merge(&tx, "b", "me", &[], &[ann("f2", "friend", "x", 9)], &[], &[]).unwrap();
        tx.commit().unwrap();
        assert!(latest_change(&c).unwrap() > next2);
        assert!(changes_since(&c, "me", next2, 100).unwrap().0.is_empty());
        // A cursor from the future is pulled back.
        assert_eq!(changes_since(&c, "me", 1_000_000, 100).unwrap().1, latest_change(&c).unwrap());
    }

    #[test]
    fn my_notes_and_counts() {
        let c = mem();
        upsert_annotation(&c, &ann("a1", "me", "n", 1)).unwrap();
        upsert_annotation(&c, &ann("a2", "me", "gone", 1)).unwrap();
        delete_annotation(&c, "b", "a2", "me", 2).unwrap();
        upsert_annotation(&c, &ann("f1", "friend", "theirs", 1)).unwrap();
        let (notes, replies) = my_notes(&c, "b", "me").unwrap();
        assert_eq!(notes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["a1"]);
        assert!(replies.is_empty());
        assert_eq!(my_note_counts(&c, "me").unwrap().get("b"), Some(&(1, 0)));
    }

    #[test]
    fn tokens() {
        let c = mem();
        insert_token(&c, "t1", "bot", "hash1", 1).unwrap();
        assert!(use_token(&c, "hash1", 5).unwrap());
        assert!(!use_token(&c, "nope", 5).unwrap());
        assert_eq!(list_tokens(&c).unwrap()[0].last_used_at, Some(5));
        delete_token(&c, "t1").unwrap();
        assert!(!use_token(&c, "hash1", 6).unwrap());
    }

    #[test]
    fn like_toggle_is_a_tombstone() {
        let c = mem();
        let l = Like { target_id: "a".into(), author_id: "me".into(), book_id: "b".into(), updated_at: 1, deleted: false };
        write_like(&c, &l, false).unwrap();
        write_like(&c, &Like { deleted: true, updated_at: 2, ..l.clone() }, false).unwrap();
        assert!(list_likes(&c, "b", false).unwrap().is_empty());
        assert_eq!(list_likes(&c, "b", true).unwrap().len(), 1);
    }
}
