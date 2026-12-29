use crate::{
    context::{self, Conversation},
    handoff, sessions, tool_log,
    tools::Query,
};
use pank_gleam::contracts::context::{Decision, Entry, Event, Match, Session, Speaker};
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
    #[error(transparent)]
    Policy(#[from] handoff::Error),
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
    #[serde(default)]
    all: bool,
    limit: Option<usize>,
    #[serde(default)]
    offset: usize,
    path: Option<String>,
    query: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    id: String,
    page: Option<NonZeroUsize>,
    path: Option<String>,
    #[serde(default)]
    tools: bool,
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
            continued: false,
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

fn pieces(entry: &Entry, limit: usize) -> Vec<Entry> {
    split(&entry.text, limit)
        .into_iter()
        .enumerate()
        .map(|(index, text)| Entry {
            continued: index > 0,
            text,
            ..entry.clone()
        })
        .collect()
}

fn paginate(entries: &[Entry], limit: NonZeroUsize) -> Vec<Vec<Entry>> {
    let room = limit.get().saturating_sub(LABEL_BYTES);
    let mut pages = vec![Vec::new()];
    let mut used = 0;
    for piece in entries.iter().flat_map(|entry| pieces(entry, room)) {
        let size = piece.text.len() + LABEL_BYTES;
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

fn select(saved: &Conversation, request: Request, limit: NonZeroUsize) -> Result<Event, Error> {
    let turns = context::turns(saved);
    if let Some(turn) = request.turn
        && !(1..=turns).contains(&turn)
    {
        return Err(Error::Turn { turn, turns });
    }
    let conversation = entries(saved, request.turn, request.tools);
    let pages = paginate(&conversation, limit);
    let page = match request.page {
        Some(page) => page,
        None => NonZeroUsize::MIN,
    };
    let missing = Error::Page {
        page,
        pages: pages.len(),
    };
    let total = pages.len();
    let entries = pages.into_iter().nth(page.get() - 1).ok_or(missing)?;
    Ok(Event::Page {
        entries,
        id: request.id,
        number: page,
        pages: total,
        turn: request.turn,
    })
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

fn rows(saved: &Conversation, query: Option<&str>) -> Vec<Match> {
    if let Some(term) = query {
        return entries(saved, None, false)
            .into_iter()
            .filter_map(|entry| {
                let text = excerpt(&entry.text, term)?;
                let hit = Match::Hit(Entry { text, ..entry });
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
    vec![Match::Headline(context::turns(saved), text)]
}

async fn browse(
    location: &crate::journal::Target,
    request: Browse,
    search: bool,
    default_limit: NonZeroUsize,
) -> Result<Event, Error> {
    let limit = match request.limit {
        Some(value) => NonZeroUsize::new(value),
        None => Some(default_limit),
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(sessions::Error::Time)?
        .as_secs();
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
            page.push(Session {
                project: record.project.clone(),
                id: record.id.clone(),
                age: now.saturating_sub(record.active),
                current: record.current,
                message: row,
            });
            if limit.is_some_and(|size| page.len() == size.get()) {
                return false;
            }
        }
        true
    })
    .await?;
    let event = Event::Index(results);
    Ok(event)
}

pub async fn execute(
    query: Query,
    target: Option<&crate::journal::Target>,
    file: Option<&Path>,
    arguments: &str,
) -> Result<String, Error> {
    let location = target.ok_or(Error::Detached)?;
    let Decision::Sizes(rows, bytes) = handoff::decide(file, Event::PageSize).await? else {
        let reason = handoff::Error::Policy("expected page sizes");
        let error = Error::Policy(reason);
        return Err(error);
    };
    let event = if matches!(query, Query::Read) {
        let mut request = serde_json::from_str::<Request>(arguments)?;
        let requested = request.path.take();
        let path = project(requested, &location.project)?;
        let (id, saved) = sessions::resolve(location, path, &request.id).await?;
        request.id = id;
        select(&saved, request, bytes)?
    } else {
        let request = serde_json::from_str::<Browse>(arguments)?;
        browse(location, request, matches!(query, Query::Search), rows).await?
    };
    let page = handoff::prompt(file, event).await?;
    Ok(page)
}
