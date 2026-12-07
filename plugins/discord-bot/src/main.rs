//! A Discord bot for book-sharing: `/notes`, `/shelf`, `/recent`, and
//! forwarding new notes to a channel. It reads the local plugin API of the
//! book-sharing app; see README.md for setup.

mod api;
mod embed;
mod forward;

use api::{Client, Note};
use poise::serenity_prelude as serenity;
use std::path::PathBuf;

struct Data {
    api: Client,
}
type Error = Box<dyn std::error::Error + Send + Sync>;
type Context<'a> = poise::Context<'a, Data, Error>;

const MAX_EMBEDS: usize = 10;

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn env_flag(name: &str) -> bool {
    matches!(env(name).as_deref(), Some("1" | "true" | "yes"))
}

fn env_id(name: &str) -> Option<u64> {
    env(name).map(|v| v.parse().unwrap_or_else(|_| panic!("{name} must be a number (Discord id)")))
}

/// Send a reply, or the API error in words a Discord user understands.
async fn reply_or_error<F>(ctx: Context<'_>, build: F) -> Result<(), Error>
where
    F: std::future::Future<Output = anyhow::Result<poise::CreateReply>>,
{
    let reply = match build.await {
        Ok(r) => r,
        Err(e) => poise::CreateReply::default().content(api::friendly(&e)).ephemeral(true),
    };
    ctx.send(reply).await?;
    Ok(())
}

/// Fit as many notes as Discord allows in one message.
fn note_embeds<'a>(author: &str, items: impl Iterator<Item = (&'a str, &'a Note)>) -> Vec<serenity::CreateEmbed> {
    let mut used = 0;
    let mut out = Vec::new();
    for (title, n) in items {
        let size = embed::note_size(title, n);
        if out.len() == MAX_EMBEDS || (used + size > embed::MESSAGE_BUDGET && !out.is_empty()) {
            break;
        }
        used += size;
        out.push(embed::note_embed(author, title, n));
    }
    out
}

async fn autocomplete_book(ctx: Context<'_>, partial: &str) -> serenity::CreateAutocompleteResponse {
    let partial = partial.to_lowercase();
    let mut books = ctx.data().api.books().await.unwrap_or_default();
    books.retain(|b| b.annotations > 0 && b.title.to_lowercase().contains(&partial));
    books.sort_by_key(|b| std::cmp::Reverse(b.annotations));
    let choices = books
        .into_iter()
        .take(25)
        .map(|b| serenity::AutocompleteChoice::new(embed::truncate(&b.title, 95), b.id))
        .collect();
    serenity::CreateAutocompleteResponse::new().set_choices(choices)
}

/// Show my notes in a book
#[poise::command(
    slash_command,
    name_localized("zh-CN", "批注"),
    description_localized("zh-CN", "查看我在一本书里的批注")
)]
async fn notes(
    ctx: Context<'_>,
    #[description = "Book"]
    #[name_localized("zh-CN", "书名")]
    #[description_localized("zh-CN", "书名")]
    #[autocomplete = "autocomplete_book"]
    book: String,
    #[description = "Only notes containing this text"]
    #[name_localized("zh-CN", "关键词")]
    #[description_localized("zh-CN", "只看包含这段文字的批注")]
    keyword: Option<String>,
) -> Result<(), Error> {
    ctx.defer().await?;
    let api = ctx.data().api.clone();
    reply_or_error(ctx, async move {
        let books = api.books().await?;
        // The value is a book id when picked from the suggestions, else typed text.
        let needle = book.to_lowercase();
        let found = books.iter().find(|b| b.id == book).or_else(|| {
            books
                .iter()
                .filter(|b| b.title.to_lowercase().contains(&needle))
                .max_by_key(|b| b.annotations)
        });
        let Some(found) = found else {
            return Ok(poise::CreateReply::default().content(format!("找不到书名包含「{book}」的书。")).ephemeral(true));
        };
        let author = api.me().await?.name;
        let mut list = api.notes(&found.id).await?.annotations;
        if let Some(k) = keyword.as_deref().map(str::to_lowercase) {
            list.retain(|n| n.quote.to_lowercase().contains(&k) || n.note.to_lowercase().contains(&k));
        }
        list.sort_by_key(|n| std::cmp::Reverse(n.created_at));
        if list.is_empty() {
            return Ok(poise::CreateReply::default().content(format!("《{}》里还没有符合条件的批注。", found.title)));
        }
        let embeds = note_embeds(&author, list.iter().map(|n| (found.title.as_str(), n)));
        let header = if embeds.len() < list.len() {
            format!("《{}》共 {} 条批注，下面是最新的 {} 条：", found.title, list.len(), embeds.len())
        } else {
            format!("《{}》共 {} 条批注：", found.title, list.len())
        };
        Ok(embeds.into_iter().fold(poise::CreateReply::default().content(header), |r, e| r.embed(e)))
    })
    .await
}

/// List the books I have notes in
#[poise::command(
    slash_command,
    name_localized("zh-CN", "书架"),
    description_localized("zh-CN", "列出我写过批注的书")
)]
async fn shelf(ctx: Context<'_>) -> Result<(), Error> {
    ctx.defer().await?;
    let api = ctx.data().api.clone();
    reply_or_error(ctx, async move {
        let author = api.me().await?.name;
        let mut books = api.books().await?;
        books.retain(|b| b.annotations + b.replies > 0);
        books.sort_by_key(|b| std::cmp::Reverse(b.annotations));
        if books.is_empty() {
            return Ok(poise::CreateReply::default().content("还没有写过批注。"));
        }
        let mut text = String::new();
        for b in &books {
            let by = if b.author.is_empty() { String::new() } else { format!(" · {}", embed::truncate(&b.author, 40)) };
            let line = format!("**《{}》**{by}\n{} 条批注，{} 条回复\n\n", embed::truncate(&b.title, 80), b.annotations, b.replies);
            if text.chars().count() + line.chars().count() > 3800 {
                text.push('…');
                break;
            }
            text.push_str(&line);
        }
        let e = serenity::CreateEmbed::new()
            .title(format!("{author} 的书架"))
            .description(text.trim_end())
            .color(0x8D6E63);
        Ok(poise::CreateReply::default().embed(e))
    })
    .await
}

/// Show my latest notes across all books
#[poise::command(
    slash_command,
    name_localized("zh-CN", "最近"),
    description_localized("zh-CN", "查看我最近写的批注")
)]
async fn recent(ctx: Context<'_>) -> Result<(), Error> {
    ctx.defer().await?;
    let api = ctx.data().api.clone();
    reply_or_error(ctx, async move {
        let author = api.me().await?.name;
        let mut all: Vec<(String, Note)> = Vec::new();
        for b in api.books().await?.into_iter().filter(|b| b.annotations > 0) {
            let notes = api.notes(&b.id).await?;
            all.extend(notes.annotations.into_iter().map(|n| (b.title.clone(), n)));
        }
        if all.is_empty() {
            return Ok(poise::CreateReply::default().content("还没有写过批注。"));
        }
        all.sort_by_key(|(_, n)| std::cmp::Reverse(n.created_at));
        let embeds = note_embeds(&author, all.iter().map(|(t, n)| (t.as_str(), n)));
        Ok(embeds.into_iter().fold(poise::CreateReply::default(), |r, e| r.embed(e)))
    })
    .await
}

/// `discord-bot check`: test the book-sharing side without Discord.
async fn check(api: &Client) -> anyhow::Result<()> {
    let me = api.me().await?;
    println!("✓ 已连接 book-sharing，读者：{}", me.name);
    let books = api.books().await?;
    let with_notes: Vec<_> = books.iter().filter(|b| b.annotations > 0).collect();
    println!("✓ 书库 {} 本，其中 {} 本有你的批注", books.len(), with_notes.len());
    for b in with_notes.iter().take(5) {
        let notes = api.notes(&b.id).await?;
        println!("  《{}》{} 条", b.title, notes.annotations.len());
        if let Some(n) = notes.annotations.iter().max_by_key(|n| n.created_at) {
            println!("    最新：{}", embed::note_text(n).replace('\n', " "));
        }
    }
    let cursor = api.cursor().await?;
    println!("… 等待新批注（30 秒内在应用里写一条试试）");
    let page = api.changes(cursor, 30).await?;
    match page.changes.first() {
        Some(c) => println!("✓ 收到变更：《{}》{:?}", c.book_title, c.item),
        None => println!("- 30 秒内没有新批注"),
    }
    Ok(())
}

/// Where `.env` and `state.json` live: the working directory if it has a
/// `.env`, else the bot's own folder (a login task starts elsewhere).
fn home_dir() -> PathBuf {
    if std::path::Path::new(".env").exists() {
        return PathBuf::from(".");
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

#[tokio::main]
async fn main() {
    let home = home_dir();
    let _ = dotenvy::from_path(home.join(".env"));
    let api_token = env("BOOK_SHARING_TOKEN").expect("BOOK_SHARING_TOKEN is not set (see .env.example)");
    let api_url = env("BOOK_SHARING_URL").unwrap_or_else(|| "http://127.0.0.1:47130".into());
    if std::env::args().nth(1).as_deref() == Some("check") {
        if let Err(e) = check(&Client::new(&api_url, &api_token)).await {
            eprintln!("✗ {}", api::friendly(&e));
            std::process::exit(1);
        }
        return;
    }
    let discord_token = env("DISCORD_TOKEN").expect("DISCORD_TOKEN is not set (see .env.example)");
    let guild = env_id("DISCORD_GUILD_ID").map(serenity::GuildId::new);
    let channel = env_id("DISCORD_CHANNEL_ID").map(serenity::ChannelId::new);
    let cfg = forward::Config { highlights: env_flag("FORWARD_HIGHLIGHTS"), replies: env_flag("FORWARD_REPLIES") };
    let state_path = env("STATE_FILE").map(PathBuf::from).unwrap_or_else(|| home.join("state.json"));

    let api = Client::new(&api_url, &api_token);
    match api.me().await {
        Ok(me) => println!("book-sharing: connected as {}", me.name),
        Err(e) => eprintln!("book-sharing: {} (will keep trying)", api::friendly(&e)),
    }

    let framework = poise::Framework::builder()
        .options(poise::FrameworkOptions { commands: vec![notes(), shelf(), recent()], ..Default::default() })
        .setup(move |ctx, ready, framework| {
            Box::pin(async move {
                let commands = &framework.options().commands;
                match guild {
                    Some(g) => poise::builtins::register_in_guild(ctx, commands, g).await?,
                    // Global commands can take a while to appear.
                    None => poise::builtins::register_globally(ctx, commands).await?,
                }
                println!("discord: logged in as {}", ready.user.name);
                match channel {
                    Some(channel) => {
                        let f = forward::Forwarder { http: ctx.http.clone(), api: api.clone(), channel, cfg, state_path };
                        tokio::spawn(f.run());
                        println!("discord: forwarding new notes to channel {channel}");
                    }
                    None => println!("discord: DISCORD_CHANNEL_ID not set, not forwarding"),
                }
                Ok(Data { api })
            })
        })
        .build();

    let mut client = serenity::ClientBuilder::new(discord_token, serenity::GatewayIntents::GUILDS)
        .framework(framework)
        .await
        .expect("could not create the Discord client");
    if let Err(e) = client.start().await {
        eprintln!("discord: {e}");
        std::process::exit(1);
    }
}
