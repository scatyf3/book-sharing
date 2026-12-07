//! Forward new notes to a channel, and keep the posts in step: an edited note
//! edits its post, a deleted one takes it down.
//!
//! Progress (the change cursor and which post belongs to which note) is kept
//! in a small JSON file, so a restart neither reposts nor misses anything.

use crate::api::{Change, Client, Item};
use crate::embed;
use poise::serenity_prelude as serenity;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Copy)]
pub struct Config {
    /// Also post highlights that have no comment.
    pub highlights: bool,
    /// Also post my replies.
    pub replies: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    cursor: Option<i64>,
    /// "kind:book:id" -> Discord message id
    posts: BTreeMap<String, u64>,
}

impl State {
    fn load(path: &Path) -> Self {
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn save(&self, path: &Path) {
        let tmp = path.with_extension("tmp");
        let ok = serde_json::to_vec_pretty(self)
            .ok()
            .and_then(|json| std::fs::write(&tmp, json).ok())
            .and_then(|_| std::fs::rename(&tmp, path).ok());
        if ok.is_none() {
            eprintln!("forward: could not save {}", path.display());
        }
    }
}

#[derive(Debug, PartialEq)]
enum Action {
    Post,
    Edit(u64),
    Delete(u64),
    Skip,
}

fn key(item: &Item) -> String {
    match item {
        Item::Annotation(n) => format!("annotation:{}:{}", n.book_id, n.id),
        Item::Reply(r) => format!("reply:{}:{}", r.book_id, r.id),
    }
}

fn decide(item: &Item, posted: Option<u64>, cfg: Config) -> Action {
    let wanted = match item {
        Item::Annotation(n) => {
            !n.deleted && (cfg.highlights || embed::is_paragraph_comment(n) || !n.note.trim().is_empty())
        }
        Item::Reply(r) => !r.deleted && cfg.replies,
    };
    match (wanted, posted) {
        (true, None) => Action::Post,
        (true, Some(id)) => Action::Edit(id),
        (false, Some(id)) => Action::Delete(id),
        (false, None) => Action::Skip,
    }
}

pub struct Forwarder {
    pub http: Arc<serenity::Http>,
    pub api: Client,
    pub channel: serenity::ChannelId,
    pub cfg: Config,
    pub state_path: PathBuf,
}

impl Forwarder {
    pub async fn run(self) {
        let mut state = State::load(&self.state_path);
        let mut author = String::from("book-sharing");
        let mut backoff = Duration::from_secs(5);
        let mut offline = false;
        loop {
            let cursor = match state.cursor {
                Some(c) => c,
                // First start: begin from now rather than posting the whole history.
                None => match self.api.cursor().await {
                    Ok(c) => {
                        state.cursor = Some(c);
                        state.save(&self.state_path);
                        c
                    }
                    Err(e) => {
                        self.wait(&e, &mut offline, &mut backoff).await;
                        continue;
                    }
                },
            };
            let page = match self.api.changes(cursor, 30).await {
                Ok(p) => p,
                Err(e) => {
                    self.wait(&e, &mut offline, &mut backoff).await;
                    continue;
                }
            };
            if offline {
                println!("forward: connected to book-sharing again");
                offline = false;
            }
            backoff = Duration::from_secs(5);
            if !page.changes.is_empty()
                && let Ok(me) = self.api.me().await
            {
                author = me.name;
            }
            let mut done = cursor;
            let mut failed = false;
            for change in &page.changes {
                if let Err(e) = self.apply(&mut state, &author, change).await {
                    eprintln!("forward: Discord refused a post, will retry: {e}");
                    failed = true;
                    break;
                }
                done = change.seq;
            }
            state.cursor = Some(if failed { done } else { page.next });
            state.save(&self.state_path);
            if failed {
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
        }
    }

    async fn wait(&self, e: &anyhow::Error, offline: &mut bool, backoff: &mut Duration) {
        if !*offline {
            eprintln!("forward: {}", crate::api::friendly(e));
            *offline = true;
        }
        tokio::time::sleep(*backoff).await;
        *backoff = (*backoff * 2).min(Duration::from_secs(60));
    }

    async fn apply(&self, state: &mut State, author: &str, change: &Change) -> serenity::Result<()> {
        let key = key(&change.item);
        let embed = || match &change.item {
            Item::Annotation(n) => embed::note_embed(author, &change.book_title, n),
            Item::Reply(r) => embed::reply_embed(author, &change.book_title, r),
        };
        match decide(&change.item, state.posts.get(&key).copied(), self.cfg) {
            Action::Skip => {}
            Action::Post => {
                let msg = self.channel.send_message(&*self.http, serenity::CreateMessage::new().embed(embed())).await?;
                state.posts.insert(key, msg.id.get());
            }
            Action::Edit(id) => {
                let edit = serenity::EditMessage::new().embed(embed());
                if self.channel.edit_message(&*self.http, id, edit).await.is_err() {
                    // Most likely someone deleted the post by hand: post it again.
                    let msg = self.channel.send_message(&*self.http, serenity::CreateMessage::new().embed(embed())).await?;
                    state.posts.insert(key, msg.id.get());
                }
            }
            Action::Delete(id) => {
                // Already gone is fine.
                let _ = self.channel.delete_message(&*self.http, id).await;
                state.posts.remove(&key);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Note, Reply};

    fn note(color: &str, text: &str, deleted: bool) -> Item {
        Item::Annotation(Note {
            id: "a".into(), book_id: "b".into(), quote: "q".into(), note: text.into(), color: color.into(),
            created_at: 0, deleted,
        })
    }

    #[test]
    fn decides_what_to_post() {
        let cfg = Config { highlights: false, replies: false };
        assert_eq!(decide(&note("none", "", false), None, cfg), Action::Post, "paragraph comment");
        assert_eq!(decide(&note("yellow", "想法", false), None, cfg), Action::Post, "highlight with a comment");
        assert_eq!(decide(&note("yellow", "", false), None, cfg), Action::Skip, "bare highlight");
        assert_eq!(decide(&note("yellow", "", false), None, Config { highlights: true, ..cfg }), Action::Post);
        assert_eq!(decide(&note("none", "改了", false), Some(9), cfg), Action::Edit(9));
        assert_eq!(decide(&note("none", "", true), Some(9), cfg), Action::Delete(9));
        assert_eq!(decide(&note("yellow", "", false), Some(9), cfg), Action::Delete(9), "comment removed");
        assert_eq!(decide(&note("none", "", true), None, cfg), Action::Skip);
        let reply = Item::Reply(Reply {
            id: "r".into(), book_id: "b".into(), text: "t".into(), quote: "q".into(), created_at: 0, deleted: false,
        });
        assert_eq!(decide(&reply, None, cfg), Action::Skip);
        assert_eq!(decide(&reply, None, Config { replies: true, ..cfg }), Action::Post);
        assert_ne!(key(&reply), key(&note("none", "", false)));
    }

    #[test]
    fn state_round_trips() {
        let dir = std::env::temp_dir().join(format!("bs-bot-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");
        let s = State { cursor: Some(42), posts: [("annotation:b:a".to_string(), 7)].into() };
        s.save(&path);
        let back = State::load(&path);
        assert_eq!(back.cursor, Some(42));
        assert_eq!(back.posts.get("annotation:b:a"), Some(&7));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
