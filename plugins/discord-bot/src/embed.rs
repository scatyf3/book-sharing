//! How notes look in Discord.

use crate::api::{Note, Reply};
use poise::serenity_prelude as serenity;

/// Book text is quoted at most this long: enough to recognise the passage,
/// not enough to post the book.
pub const QUOTE_CHARS: usize = 200;
const NOTE_CHARS: usize = 1500;
/// Discord allows 6000 characters across all embeds of a message.
pub const MESSAGE_BUDGET: usize = 5500;

pub fn truncate(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

/// Markdown block quote, safe for multi-line text.
fn quote_block(s: &str) -> String {
    truncate(s, QUOTE_CHARS).lines().map(|l| format!("> {l}")).collect::<Vec<_>>().join("\n")
}

pub fn color(name: &str) -> u32 {
    match name {
        "yellow" => 0xF5C542,
        "green" => 0x6CC24A,
        "blue" => 0x4A90E2,
        "pink" => 0xE86AA8,
        _ => 0x9E9E9E, // "none": a paragraph comment
    }
}

pub fn is_paragraph_comment(n: &Note) -> bool {
    n.color == "none"
}

fn timestamp(ms: i64) -> Option<serenity::Timestamp> {
    serenity::Timestamp::from_millis(ms).ok()
}

pub fn note_text(n: &Note) -> String {
    let mut text = quote_block(&n.quote);
    if !n.note.trim().is_empty() {
        text.push_str("\n\n");
        text.push_str(&truncate(&n.note, NOTE_CHARS));
    }
    text
}

pub fn note_embed(author: &str, book_title: &str, n: &Note) -> serenity::CreateEmbed {
    let kind = if is_paragraph_comment(n) { "段评" } else { "划线" };
    let mut e = serenity::CreateEmbed::new()
        .author(serenity::CreateEmbedAuthor::new(author))
        .title(format!("《{}》", truncate(book_title, 200)))
        .description(note_text(n))
        .color(color(&n.color))
        .footer(serenity::CreateEmbedFooter::new(kind));
    if let Some(t) = timestamp(n.created_at) {
        e = e.timestamp(t);
    }
    e
}

pub fn reply_embed(author: &str, book_title: &str, r: &Reply) -> serenity::CreateEmbed {
    let mut e = serenity::CreateEmbed::new()
        .author(serenity::CreateEmbedAuthor::new(author))
        .title(format!("《{}》", truncate(book_title, 200)))
        .description(format!("{}\n\n↳ {}", quote_block(&r.quote), truncate(&r.text, NOTE_CHARS)))
        .color(0x9E9E9E)
        .footer(serenity::CreateEmbedFooter::new("回复"));
    if let Some(t) = timestamp(r.created_at) {
        e = e.timestamp(t);
    }
    e
}

/// Rough size of an embed for the per-message budget.
pub fn note_size(book_title: &str, n: &Note) -> usize {
    note_text(n).chars().count() + book_title.chars().count() + 60
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_by_characters() {
        assert_eq!(truncate("  短  ", 10), "短");
        assert_eq!(truncate("一二三四五", 3), "一二…");
        assert_eq!(truncate("abc", 3), "abc");
    }

    #[test]
    fn quotes_every_line() {
        let n = Note {
            id: "a".into(), book_id: "b".into(), quote: "第一行\n第二行".into(), note: "想法".into(),
            color: "none".into(), created_at: 0, deleted: false,
        };
        assert_eq!(note_text(&n), "> 第一行\n> 第二行\n\n想法");
        assert!(is_paragraph_comment(&n));
    }
}
