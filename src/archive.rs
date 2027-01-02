use crate::{
    context::{self, Conversation},
    handoff, sessions, tool_log,
    tools::Query,
};
use pank_gleam::contracts::context::{Decision, Entry, Event, Match, Session, Speaker};
use serde_json::Value;
use std::{
    num::{NonZeroI64, NonZeroUsize},
    path::Path,
};

const LABEL_BYTES: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("This conversation is not saved in a project")]
    Detached,
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("No page {page}; the last page is {pages}")]
    Page { page: NonZeroI64, pages: usize },
    #[error("Page offset is out of range: {0}")]
    PageOffset(#[from] std::num::TryFromIntError),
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
    page: Option<NonZeroI64>,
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

fn entries(saved: &Conversation, end: usize, selected: Option<usize>, tools: bool) -> Vec<Entry> {
    let mut turn = 0_usize;
    let mut found = Vec::new();
    for (index, item) in saved.history.iter().take(end).enumerate() {
        if context::user(item) {
            turn += 1;
        }
        if saved.omitted.contains(&turn) || selected.is_some_and(|number| number != turn) {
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

fn paginate(entries: Vec<Entry>, limit: NonZeroUsize) -> Vec<Vec<Entry>> {
    let mut pages = Vec::new();
    let mut page = Vec::new();
    let mut remaining = limit.get();
    for mut entry in entries.into_iter().rev() {
        loop {
            let room = remaining.saturating_sub(LABEL_BYTES);
            let start = entry.text.len().saturating_sub(room);
            let mut cut = entry.text.ceil_char_boundary(start);
            if cut == 0 {
                remaining = room - entry.text.len();
                page.push(entry);
                break;
            }
            if cut == entry.text.len() && page.is_empty() {
                cut = entry.text.floor_char_boundary(cut - 1);
            }
            if cut < entry.text.len() {
                let text = entry.text.split_off(cut);
                page.push(Entry {
                    continued: cut > 0,
                    speaker: entry.speaker.clone(),
                    turn: entry.turn,
                    text,
                });
            }
            page.reverse();
            pages.push(page);
            page = Vec::new();
            remaining = limit.get();
            if cut == 0 {
                break;
            }
        }
    }
    if !page.is_empty() || pages.is_empty() {
        page.reverse();
        pages.push(page);
    }
    pages.reverse();
    pages
}

pub fn page(
    entries: Vec<Entry>,
    limit: NonZeroUsize,
    page: NonZeroI64,
) -> Result<(Vec<Entry>, usize), Error> {
    let pages = paginate(entries, limit);
    let total = pages.len();
    let missing = || Error::Page { page, pages: total };
    let offset = usize::try_from(page.get().unsigned_abs() - 1)?;
    let mut list = pages.into_iter();
    let found = if page.get() < 0 {
        list.nth_back(offset)
    } else {
        list.nth(offset)
    };
    let selected = found.ok_or_else(missing)?;
    Ok((selected, total))
}

pub async fn latest(
    saved: &Conversation,
    end: usize,
    file: Option<&Path>,
) -> Result<(Vec<Entry>, bool), Error> {
    let (_, bytes) = sizes(file).await?;
    let conversation = entries(saved, end, None, false);
    let latest = -NonZeroI64::from(std::num::NonZeroU8::MIN);
    let (recent, total) = page(conversation, bytes, latest)?;
    Ok((recent, total > 1))
}

fn select(saved: &Conversation, request: Request, limit: NonZeroUsize) -> Result<Event, Error> {
    let turns = context::turns(saved);
    if let Some(turn) = request.turn
        && !(1..=turns).contains(&turn)
    {
        return Err(Error::Turn { turn, turns });
    }
    let end = saved.history.len();
    let conversation = entries(saved, end, request.turn, request.tools);
    let page = match request.page {
        Some(page) => page,
        None => NonZeroI64::from(std::num::NonZeroU8::MIN),
    };
    let (entries, total) = self::page(conversation, limit, page)?;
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
        let end = saved.history.len();
        return entries(saved, end, None, false)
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
        .filter(|item| context::user(item))
        .enumerate()
        .find(|(index, _)| !saved.omitted.contains(&(index + 1)))
        .map(|(_, item)| item)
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

async fn sizes(file: Option<&Path>) -> Result<(NonZeroUsize, NonZeroUsize), Error> {
    let Decision::Sizes(rows, bytes) = handoff::decide(file, Event::PageSize).await? else {
        let reason = handoff::Error::Policy("expected page sizes");
        let error = Error::Policy(reason);
        return Err(error);
    };
    Ok((rows, bytes))
}

pub async fn execute(
    query: Query,
    target: Option<&crate::journal::Target>,
    file: Option<&Path>,
    arguments: &str,
) -> Result<String, Error> {
    let location = target.ok_or(Error::Detached)?;
    let (rows, bytes) = sizes(file).await?;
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

#[cfg(test)]
mod tests {
    use super::{Entry, NonZeroI64, NonZeroUsize, Speaker};

    #[test]
    fn references_fill_from_the_latest_message() {
        let original = "\u{754c}".repeat(11_000);
        let entries = vec![
            Entry {
                speaker: Speaker::Assistant,
                turn: 1,
                continued: false,
                text: original.clone(),
            },
            Entry {
                speaker: Speaker::User,
                turn: 2,
                continued: false,
                text: "next".to_owned(),
            },
        ];
        let read = |number: i64| -> Result<_, super::Error> {
            let index = NonZeroI64::try_from(number)?;
            let limit = NonZeroUsize::try_from(32_000_usize)?;
            let history = entries.clone();
            let (page, total) = super::page(history, limit, index)?;
            let parts = page
                .into_iter()
                .map(|item| (item.turn, item.continued, item.text))
                .collect::<Vec<_>>();
            Ok((parts, total))
        };
        let (head, tail) = original.split_at(1_134);
        let previous = vec![(1, false, head.to_owned())];
        let recent = vec![(1, true, tail.to_owned()), (2, false, "next".to_owned())];
        for (index, expected) in [(1, &previous), (-2, &previous), (2, &recent), (-1, &recent)] {
            let result = read(index);
            let actual = result.as_ref().map(|(items, count)| (items, *count));
            assert_eq!(actual.ok(), Some((expected, 2)), "{result:?}");
        }
    }
}
