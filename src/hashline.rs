use crate::digest;

use std::collections::BTreeMap;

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

pub fn apply(original: &str, changes: &[Change]) -> Result<String, Error> {
    let snapshot = digest::extend(digest::SEED, original);
    let mut edits = targets(snapshot, changes)?;
    let newline = if original.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut result = String::new();
    for (index, line) in original.split_inclusive('\n').enumerate() {
        match edits.remove(&(index + 1)) {
            Some(change) => {
                let replacement = render(line, change, newline);
                result.push_str(&replacement);
            }
            None => result.push_str(line),
        }
    }
    if !edits.is_empty() {
        return Err(Error::Stale);
    }
    Ok(result)
}
