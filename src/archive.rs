use crate::{
    context::{self, Conversation},
    hooks,
    modules::Extension,
    sessions, tool_log,
    tools::Query,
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
    #[error("Provide a non-empty project path")]
    Path,
    #[error("sessions.scm: {0}")]
    Policy(&'static str),
    #[error("Provide a non-empty search query")]
    Query,
    #[error("Choose a project path or all, not both")]
    Scope,
    #[error(transparent)]
    Sessions(#[from] sessions::Error),
    #[error("No turn {turn}; the last turn is {turns}")]
    Turn { turn: usize, turns: usize },
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Browse {
    all: bool,
    limit: usize,
    offset: usize,
    path: Option<String>,
    query: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    id: String,
    limit: NonZeroUsize,
    page: NonZeroUsize,
    path: Option<String>,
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

fn entries(saved: &Conversation, selected: Option<usize>, tools: bool) -> Vec<Entry> {
    let mut turn = 0_usize;
    let mut found = Vec::new();
    for (index, item) in saved.history.iter().enumerate() {
        if context::user(item) {
            turn += 1;
        }
        if selected.is_some_and(|number| number != turn) {
            continue;
        }
        let spoken = match tool_log::entry(saved, index, item) {
            Some(entry) if tools => tool(&entry),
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
    let entries = entries(saved, request.turn, request.tools);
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

fn project(path: Option<String>, current: &str) -> Result<Option<String>, Error> {
    match path.as_deref() {
        Some(name) if name.trim().is_empty() => Err(Error::Path),
        Some(".") => {
            let name = current.to_owned();
            let here = Some(name);
            Ok(here)
        }
        _ => Ok(path),
    }
}

fn scope(request: &Browse, current: &str) -> Result<sessions::Scope, Error> {
    let requested = request.path.clone();
    let path = project(requested, current)?;
    let selected = match (request.all, path) {
        (true, Some(_)) => return Err(Error::Scope),
        (true, None) => sessions::Scope::All,
        (false, Some(name)) => sessions::Scope::Project(name),
        (false, None) => {
            let name = current.to_owned();
            sessions::Scope::Project(name)
        }
    };
    Ok(selected)
}

fn excerpt(text: &str, query: &str) -> Option<String> {
    let index = text.find(query)?;
    let before = text.get(..index)?;
    let after = text.get(index + query.len()..)?;
    let start = before
        .char_indices()
        .rev()
        .nth(79)
        .map_or(0, |(pos, _)| pos);
    let lead = before.get(start..)?;
    let tail: String = after.chars().take(80).collect();
    let snippet = format!("{lead}{query}{tail}");
    Some(snippet)
}

fn rows(saved: &Conversation, query: Option<&str>) -> Vec<Value> {
    if let Some(term) = query {
        return entries(saved, None, false)
            .into_iter()
            .filter_map(|entry| {
                let text = excerpt(&entry.text, term)?;
                let hit = serde_json::json!(Entry { text, ..entry });
                Some(hit)
            })
            .collect();
    }
    let text: String = saved
        .history
        .iter()
        .find(|item| context::user(item))
        .map(context::headline)
        .into_iter()
        .collect();
    let text: String = text.chars().take(160).collect();
    vec![serde_json::json!({"text":text,"turns":context::turns(saved)})]
}

async fn browse(
    location: &crate::journal::Target,
    request: Browse,
    search: bool,
) -> Result<String, Error> {
    let selected = scope(&request, &location.project)?;
    let query = match (search, request.query) {
        (true, Some(term)) if !term.trim().is_empty() => Some(term),
        (false, None) => None,
        _ => return Err(Error::Query),
    };
    let mut skip = request.offset;
    let initial = Vec::new();
    let results = sessions::visit(location, selected, initial, move |page, record, saved| {
        let term = query.as_deref();
        for row in rows(saved, term) {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            page.push(serde_json::json!({"project":record.project,"id":record.id,"active":record.active,"current":record.current,"message":row}));
            if page.len() == request.limit { return false; }
        }
        true
    }).await?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(sessions::Error::Time)?
        .as_secs();
    let page = serde_json::json!({"now":now,"rows":results}).to_string();
    Ok(page)
}

pub async fn execute(
    query: Query,
    conversation: &Conversation,
    file: Option<&Path>,
    arguments: &str,
) -> Result<String, Error> {
    let location = conversation
        .journal
        .target
        .as_ref()
        .ok_or(Error::Detached)?;
    if !matches!(query, Query::Read) {
        let requested = policy(file, "session-index-request", arguments).await?;
        let request = serde_json::from_str::<Browse>(&requested)?;
        let page = browse(location, request, matches!(query, Query::Search)).await?;
        return policy(file, "session-index-page", &page).await;
    }
    let requested = policy(file, "read-session-request", arguments).await?;
    let mut request = serde_json::from_str::<Request>(&requested)?;
    let requested_path = request.path.take();
    let path = project(requested_path, &location.project)?;
    let (id, saved) = sessions::resolve(location, path, &request.id).await?;
    request.id = id;
    let page = select(&saved, &request)?.to_string();
    policy(file, "read-session-page", &page).await
}
