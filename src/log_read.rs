use crate::command_output::{self, Error, Fragment, Log, Position};
use crate::digest;
use crate::edit::Strategy;
use regex::Regex;
use std::{collections::BTreeSet, fs::File, io::Read as _, sync::Arc};

const PAGE: usize = 60 * 1024;

#[derive(serde::Deserialize, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Query {
    after: Option<String>,
    #[serde(default)]
    anchors: bool,
    #[serde(default)]
    context: usize,
    end: Option<usize>,
    pattern: Option<String>,
    ranges: Option<Vec<LineRange>>,
    start: Option<usize>,
    tail: Option<usize>,
}

#[derive(serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct LineRange {
    end: usize,
    start: usize,
}

struct Page {
    body: String,
    cursors: Vec<String>,
    pattern: Option<Regex>,
    snapshot: Option<u64>,
}

fn file_end(query: &Query) -> Result<Option<usize>, Error> {
    let Some(ranges) = &query.ranges else {
        return Ok(query.end);
    };
    let count = ranges.len();
    if !(1..=64).contains(&count)
        || query.start.is_some()
        || query.end.is_some()
        || query.tail.is_some()
        || query.pattern.is_some()
        || query.context != 0
    {
        return Err(Error::Range);
    }
    let mut end = 0;
    for range in ranges {
        if range.start <= end || range.end < range.start {
            return Err(Error::Range);
        }
        end = range.end;
    }
    let limit = Some(end);
    Ok(limit)
}

fn position(cursor: &str) -> Result<Position, Error> {
    let (line, offset) = match cursor.split_once('+') {
        Some((line, bytes)) => (line, bytes.parse()?),
        None => (cursor, 0),
    };
    let line = line.parse()?;
    Ok(Position { line, offset })
}

fn cursor(pos: Position) -> String {
    if pos.offset == 0 {
        return pos.line.to_string();
    }
    format!("{}+{}", pos.line, pos.offset)
}

fn start(query: &Query, total: usize, after: Position) -> Result<Position, Error> {
    if after.line > total || query.end == Some(0) || query.context > 64 {
        return Err(Error::Range);
    }
    let line = match (query.tail, query.start, &query.after) {
        (Some(tail), None, None) if query.end.is_none() && tail > 0 => total.saturating_sub(tail),
        (None, None, _) => return Ok(after),
        (None, Some(first), None) if query.end.is_none_or(|end| end >= first) => {
            first.checked_sub(1).ok_or(Error::Range)?
        }
        _ => return Err(Error::Range),
    };
    Ok(Position { line, offset: 0 })
}

fn row(name: &str, piece: &Fragment<'_>, snapshot: Option<u64>) -> String {
    let number = piece.position.line + 1;
    let offset = piece.position.offset;
    let suffix = if offset == 0 {
        String::new()
    } else {
        format!("+{offset}")
    };
    let text = piece.text.trim_end_matches('\n');
    if let Some(snapshot) = snapshot {
        let anchor = crate::hashline::anchor(snapshot, number);
        return format!("{anchor}{suffix}|{text}\n");
    }
    format!("{name}:{number}{suffix}: {text}\n")
}

fn matches(
    log: &Log,
    pattern: &Regex,
    query: &Query,
    from: Position,
) -> Result<BTreeSet<usize>, Error> {
    let mut hits = BTreeSet::new();
    let mut line = String::new();
    let first = from.line.saturating_sub(query.context);
    command_output::scan(log, false, |piece| {
        let index = piece.position.line;
        if query.end.is_some_and(|end| index >= end) {
            return false;
        }
        if index < first {
            return true;
        }
        line.push_str(piece.text);
        if piece.next.offset != 0 {
            return true;
        }
        let text = line.trim_end_matches(['\r', '\n']);
        if pattern.is_match(text) {
            hits.insert(index);
        }
        line.clear();
        hits.len() < PAGE
    })?;
    Ok(hits)
}

fn section(
    page: &mut Page,
    name: &str,
    log: &Log,
    query: &Query,
    after: Position,
) -> Result<(), Error> {
    let total = command_output::lines(log, false);
    let from = start(query, total, after)?;
    let hits = page
        .pattern
        .as_ref()
        .map(|pattern| matches(log, pattern, query, from))
        .transpose()?;
    let mut last = Position {
        line: from.line.min(total),
        offset: from.offset,
    };
    let mut found = from.offset == 0;
    let warning = command_output::gap(log);
    if !warning.is_empty() {
        page.body.push_str(name);
        page.body.push_str(warning);
    }
    let mut ranges = query.ranges.as_ref().map(|items| items.iter().peekable());
    command_output::scan(log, false, |piece| {
        let point = piece.position;
        let number = point.line + 1;
        if query.end.is_some_and(|end| number > end) {
            return false;
        }
        if point < from {
            return true;
        }
        found |= point == from;
        if let Some(remaining) = &mut ranges {
            while remaining.next_if(|range| range.end < number).is_some() {}
            let Some(range) = remaining.peek() else {
                return false;
            };
            if number < range.start {
                return true;
            }
        }
        if let Some(selected) = &hits {
            let start = point.line.saturating_sub(query.context);
            let end = point.line.saturating_add(query.context);
            if selected.range(start..=end).next().is_none() {
                last = piece.next;
                return true;
            }
        }
        let line = row(name, &piece, page.snapshot);
        if page.body.len() + line.len() > PAGE {
            last = point;
            return false;
        }
        page.body.push_str(&line);
        last = piece.next;
        true
    })?;
    if !found {
        return Err(Error::Range);
    }
    let next = cursor(last);
    page.cursors.push(next);
    Ok(())
}

fn render(logs: Vec<(String, Log)>, query: &Query, snapshot: Option<u64>) -> Result<String, Error> {
    let pattern = query.pattern.as_deref().map(Regex::new).transpose()?;
    let positions = match &query.after {
        Some(after) => after
            .split(',')
            .map(position)
            .collect::<Result<Vec<_>, _>>()?,
        None => vec![Position::default(); logs.len()],
    };
    if positions.len() != logs.len() {
        return Err(Error::Range);
    }
    let mut page = Page {
        body: String::new(),
        snapshot,
        cursors: Vec::new(),
        pattern,
    };
    for ((name, log), after) in logs.into_iter().zip(positions) {
        section(&mut page, &name, &log, query, after)?;
    }
    let after = page.cursors.join(",");
    Ok(format!("{}after: {after}", page.body))
}

pub fn file(file: File, name: String, query: &Query, strategy: Strategy) -> Result<String, Error> {
    let file = Arc::new(file);
    let mut log = Log::default();
    let mut snapshot = match strategy {
        Strategy::All if query.anchors => Some(digest::SEED),
        Strategy::Hashline => Some(digest::SEED),
        Strategy::All | Strategy::Exact | Strategy::Patch => None,
    };
    if snapshot.is_none() && *query == Query::default() {
        let mut buffer = Vec::new();
        file.as_ref()
            .take(crate::bounded::LIMIT + 1)
            .read_to_end(&mut buffer)?;
        let text = String::from_utf8_lossy(&buffer);
        let size = text.len();
        if u64::try_from(size)? <= crate::bounded::LIMIT {
            let raw = text.into_owned();
            return Ok(raw);
        }
        command_output::publish(&mut log, &file, &buffer);
    } else {
        let digest = snapshot.as_mut();
        let end = file_end(query)?;
        index(&file, &mut log, end, digest)?;
    }
    command_output::end(&mut log, false);
    render(vec![(name, log)], query, snapshot)
}

fn index(
    file: &Arc<File>,
    log: &mut Log,
    end: Option<usize>,
    mut snapshot: Option<&mut u64>,
) -> Result<(), Error> {
    let mut reader = file.as_ref();
    let mut buffer = vec![0; PAGE];
    while snapshot.is_some() || end.is_none_or(|line| command_output::lines(log, false) < line) {
        let size = reader.read(&mut buffer)?;
        if size == 0 {
            break;
        }
        let bytes = buffer.get(..size).ok_or(Error::Range)?;
        if let Some(hash) = snapshot.as_deref_mut() {
            *hash = digest::extend_bytes(*hash, bytes);
        }
        command_output::publish(log, file, bytes);
    }
    Ok(())
}

pub async fn read(logs: Vec<(String, Log)>, query: Query) -> Result<String, Error> {
    if query.ranges.is_some() {
        return Err(Error::Range);
    }
    tokio::task::spawn_blocking(move || render(logs, &query, None)).await?
}
