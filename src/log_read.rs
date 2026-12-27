use crate::command_output::{self, Error, Fragment, Log, Position};
use regex::Regex;
use std::collections::BTreeSet;

const PAGE: usize = 60 * 1024;

#[derive(serde::Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Query {
    after: Option<String>,
    #[serde(default)]
    context: usize,
    end: Option<usize>,
    pattern: Option<String>,
    start: Option<usize>,
    tail: Option<usize>,
}

struct Page {
    body: String,
    cursors: Vec<String>,
    pattern: Option<Regex>,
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

fn row(name: &str, piece: &Fragment<'_>) -> String {
    let number = piece.position.line + 1;
    let offset = piece.position.offset;
    let suffix = if offset == 0 {
        String::new()
    } else {
        format!("+{offset}")
    };
    let text = piece.text.trim_end_matches('\n');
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
        if let Some(selected) = &hits {
            let start = point.line.saturating_sub(query.context);
            let end = point.line.saturating_add(query.context);
            if selected.range(start..=end).next().is_none() {
                last = piece.next;
                return true;
            }
        }
        let line = row(name, &piece);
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

fn render(logs: Vec<(String, Log)>, query: &Query) -> Result<String, Error> {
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
        cursors: Vec::new(),
        pattern,
    };
    for ((name, log), after) in logs.into_iter().zip(positions) {
        section(&mut page, &name, &log, query, after)?;
    }
    let after = page.cursors.join(",");
    Ok(format!("{}after: {after}", page.body))
}

pub async fn read(logs: Vec<(String, Log)>, query: Query) -> Result<String, Error> {
    tokio::task::spawn_blocking(move || render(logs, &query)).await?
}
