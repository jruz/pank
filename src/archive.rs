use crate::{
    context::{self, Conversation},
    hooks,
    modules::Extension,
    sessions, tool_log,
};
use serde_json::Value;
use std::{num::NonZeroUsize, path::Path};

const LABEL_BYTES: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("This conversation is not saved in a project")]
    Detached,
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("No page {page}; the last page is {pages}")]
    Page { page: NonZeroUsize, pages: usize },
    #[error("sessions.scm: {0}")]
    Policy(&'static str),
    #[error(transparent)]
    Sessions(#[from] sessions::Error),
    #[error("No turn {turn}; the last turn is {turns}")]
    Turn { turn: usize, turns: usize },
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    id: String,
    limit: NonZeroUsize,
    page: NonZeroUsize,
    tools: bool,
    turn: Option<usize>,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "lowercase", tag = "kind")]
enum Speaker {
    Assistant,
    Call {
        call: String,
        name: String,
    },
    Result {
        call: String,
        status: Option<String>,
    },
    User,
}

#[derive(Clone, serde::Serialize)]
struct Entry {
    #[serde(flatten)]
    speaker: Speaker,
    text: String,
    turn: usize,
}

#[derive(serde::Serialize)]
struct Piece {
    continued: bool,
    #[serde(flatten)]
    entry: Entry,
}

#[derive(serde::Serialize)]
struct Page<'pages> {
    entries: &'pages [Piece],
    id: &'pages str,
    #[serde(rename = "page")]
    number: NonZeroUsize,
    pages: usize,
    turn: Option<usize>,
}

fn message(item: &Value) -> Option<(Speaker, String)> {
    let speaker = match item.get("role")?.as_str()? {
        "assistant" => Speaker::Assistant,
        "user" => Speaker::User,
        _ => return None,
    };
    let content = item.get("content").map(context::text)?;
    (!content.is_empty()).then_some((speaker, content))
}

fn tool(entry: &Value) -> Option<(Speaker, String)> {
    let field = |key| entry.get(key).and_then(Value::as_str).map(str::to_owned);
    let call = field("call_id")?;
    if let Some(name) = field("name") {
        let arguments = field("arguments")?;
        return Some((Speaker::Call { call, name }, arguments));
    }
    let output = field("output")?;
    let status = field("status");
    Some((Speaker::Result { call, status }, output))
}

fn entries(saved: &Conversation, request: &Request) -> Vec<Entry> {
    let mut turn = 0_usize;
    let mut found = Vec::new();
    for (index, item) in saved.history.iter().enumerate() {
        if context::user(item) {
            turn += 1;
        }
        if request.turn.is_some_and(|selected| selected != turn) {
            continue;
        }
        let spoken = match tool_log::entry(saved, index, item) {
            Some(entry) if request.tools => tool(&entry),
            Some(_) => None,
            None => message(item),
        };
        let entry = spoken.map(|(speaker, text)| Entry {
            speaker,
            text,
            turn,
        });
        found.extend(entry);
    }
    found
}

fn split(text: &str, limit: usize) -> Vec<String> {
    let mut parts = vec![String::new()];
    for character in text.chars() {
        let full = parts
            .last()
            .is_some_and(|part| !part.is_empty() && part.len() + character.len_utf8() > limit);
        if full {
            let next = String::new();
            parts.push(next);
        }
        if let Some(part) = parts.last_mut() {
            part.push(character);
        }
    }
    parts
}

fn pieces(entry: &Entry, limit: usize) -> Vec<Piece> {
    split(&entry.text, limit)
        .into_iter()
        .enumerate()
        .map(|(index, text)| Piece {
            continued: index > 0,
            entry: Entry {
                text,
                ..entry.clone()
            },
        })
        .collect()
}

fn paginate(entries: &[Entry], limit: NonZeroUsize) -> Vec<Vec<Piece>> {
    let room = limit.get().saturating_sub(LABEL_BYTES);
    let mut pages = vec![Vec::new()];
    let mut used = 0;
    for piece in entries.iter().flat_map(|entry| pieces(entry, room)) {
        let size = piece.entry.text.len() + LABEL_BYTES;
        if used > 0 && used + size > limit.get() {
            let next = Vec::new();
            pages.push(next);
            used = 0;
        }
        used += size;
        if let Some(page) = pages.last_mut() {
            page.push(piece);
        }
    }
    pages
}

fn select(saved: &Conversation, request: &Request) -> Result<Value, Error> {
    let turns = context::turns(saved);
    if let Some(turn) = request.turn
        && !(1..=turns).contains(&turn)
    {
        return Err(Error::Turn { turn, turns });
    }
    let entries = entries(saved, request);
    let pages = paginate(&entries, request.limit);
    let page = request.page;
    let missing = Error::Page {
        page,
        pages: pages.len(),
    };
    let selected = pages.get(page.get() - 1).ok_or(missing)?;
    let result = Page {
        entries: selected,
        id: &request.id,
        number: page,
        pages: pages.len(),
        turn: request.turn,
    };
    let value = serde_json::to_value(result)?;
    Ok(value)
}

async fn policy(
    file: Option<&Path>,
    function: &'static str,
    argument: &str,
) -> Result<String, Error> {
    let missing = Error::Policy("expected text");
    hooks::policy(file, Extension::Sessions, function, &[argument])
        .await
        .map_err(Error::Policy)?
        .ok_or(missing)
}

pub async fn read(
    conversation: &Conversation,
    file: Option<&Path>,
    arguments: &str,
) -> Result<String, Error> {
    let location = conversation
        .journal
        .target
        .as_ref()
        .ok_or(Error::Detached)?;
    let requested = policy(file, "read-session-request", arguments).await?;
    let request = serde_json::from_str::<Request>(&requested)?;
    let saved = sessions::find(&location.root, &location.project, &request.id).await?;
    let page = select(&saved, &request)?.to_string();
    policy(file, "read-session-page", &page).await
}
