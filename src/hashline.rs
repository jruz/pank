use crate::{diff, digest};

use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Invalid line number in anchor: {0}")]
    InvalidNumber(#[from] std::num::ParseIntError),
    #[error(
        "Use nonempty lines without line breaks for before, after or replace; use [] for delete"
    )]
    Lines,
    #[error("Multiple edits for the same line")]
    Overlap,
    #[error("Stale or invalid line anchor; read the file again")]
    Stale,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    anchor: String,
    lines: Vec<String>,
    op: Operation,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Operation {
    After,
    Before,
    Delete,
    Replace,
}

pub fn anchor(snapshot: u64, number: usize) -> String {
    let label = number.to_string();
    let hash = digest::extend(snapshot, &label);
    format!("{number}#{hash:016x}")
}

fn targets(snapshot: u64, changes: &[Change]) -> Result<BTreeMap<usize, &Change>, Error> {
    let mut edits = BTreeMap::new();
    for change in changes {
        let (prefix, _) = change.anchor.split_once('#').ok_or(Error::Stale)?;
        let number = prefix.parse()?;
        if change.anchor != anchor(snapshot, number) {
            return Err(Error::Stale);
        }
        if edits.insert(number, change).is_some() {
            return Err(Error::Overlap);
        }
        if change.lines.is_empty() != matches!(change.op, Operation::Delete)
            || change.lines.iter().any(|line| line.contains(['\n', '\r']))
        {
            return Err(Error::Lines);
        }
    }
    Ok(edits)
}

fn render(line: &str, change: &Change, newline: &str) -> String {
    let body = match line
        .strip_suffix("\r\n")
        .or_else(|| line.strip_suffix('\n'))
    {
        Some(text) => text,
        None => line,
    };
    let separator = if body == line {
        newline
    } else if line.ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let inserted = change.lines.join(separator);
    let ending = if body == line { "" } else { separator };
    match change.op {
        Operation::Before => format!("{inserted}{separator}{line}"),
        Operation::After => format!("{body}{separator}{inserted}{ending}"),
        Operation::Replace => format!("{inserted}{ending}"),
        Operation::Delete => String::new(),
    }
}

fn nearby(result: &str, selected: &BTreeSet<usize>) -> String {
    let snapshot = digest::extend(digest::SEED, result);
    let mut rows = String::new();
    let mut lines = result.lines().enumerate();
    for &number in selected {
        let Some((_, line)) = lines.find(|(index, _)| index + 1 == number) else {
            break;
        };
        let label = anchor(snapshot, number);
        let text = diff::bounded(line);
        rows.push('\n');
        rows.push_str(&label);
        rows.push('|');
        rows.push_str(&text);
    }
    rows
}

pub fn apply(original: &str, changes: &[Change]) -> Result<(String, String), Error> {
    let snapshot = digest::extend(digest::SEED, original);
    let mut edits = targets(snapshot, changes)?;
    let newline = if original.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut result = String::new();
    let mut selected = BTreeSet::new();
    let mut written = 0;
    for (index, line) in original.split_inclusive('\n').enumerate() {
        if let Some(change) = edits.remove(&(index + 1)) {
            let replacement = render(line, change, newline);
            result.push_str(&replacement);
            let first = written.max(1);
            written += replacement.lines().count();
            let window = first..=written + 1;
            let nearby = window.take(diff::MAX_ROWS - selected.len());
            selected.extend(nearby);
        } else {
            result.push_str(line);
            written += 1;
        }
    }
    if !edits.is_empty() {
        return Err(Error::Stale);
    }
    let anchors = nearby(&result, &selected);
    Ok((result, anchors))
}
