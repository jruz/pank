use pank_gleam::contracts::chat::EditLine;
use std::{path::Path, str::SplitInclusive};

pub const MAX_ROWS: usize = 48;
const MAX_BYTES: usize = 320;

pub fn bounded(value: &str) -> String {
    let mut preview = String::new();
    for ch in value.chars() {
        let safe = if ch.is_control() { ' ' } else { ch };
        if preview.len() + safe.len_utf8() > MAX_BYTES {
            preview.push_str("...");
            break;
        }
        preview.push(safe);
    }
    preview
}

pub fn path(value: &Path) -> String {
    let name = value.to_string_lossy();
    bounded(&name)
}

pub fn full(lines: &mut Vec<EditLine>) -> bool {
    if lines.len() < MAX_ROWS {
        return false;
    }
    if lines.len() == MAX_ROWS {
        lines.push(EditLine::Truncated);
    }
    true
}

fn alignment(old: &SplitInclusive<'_, char>, new: &SplitInclusive<'_, char>) -> (usize, usize) {
    let left = old.clone().take(MAX_ROWS).collect::<Vec<_>>();
    let right = new.clone().take(MAX_ROWS).collect::<Vec<_>>();
    let mut best = (left.len(), right.len());
    for (removed, line) in left.iter().enumerate() {
        if let Some(added) = right.iter().position(|candidate| candidate == line)
            && removed + added < best.0 + best.1
        {
            best = (removed, added);
        }
    }
    best
}

fn content(line: &str) -> String {
    match line.strip_suffix('\n') {
        Some(text) => bounded(text),
        None => format!("{} [no newline]", bounded(line)),
    }
}

pub fn changes(lines: &mut Vec<EditLine>, original: &str, result: &str) {
    let mut old = original.split_inclusive('\n');
    let mut new = result.split_inclusive('\n');
    while let Some(last) = old.clone().next_back() {
        if new.clone().next_back() != Some(last) {
            break;
        }
        old.next_back();
        new.next_back();
    }
    let (mut before, mut after) = (1, 1);
    loop {
        let first = old.clone().next();
        let second = new.clone().next();
        if first.is_none() && second.is_none() {
            return;
        }
        if first == second {
            old.next();
            new.next();
            before += 1;
            after += 1;
            continue;
        }
        let (removed, added) = alignment(&old, &new);
        for line in old.by_ref().take(removed) {
            if full(lines) {
                return;
            }
            let text = content(line);
            let row = EditLine::Removed(before, text);
            lines.push(row);
            before += 1;
        }
        for line in new.by_ref().take(added) {
            if full(lines) {
                return;
            }
            let text = content(line);
            let row = EditLine::Added(after, text);
            lines.push(row);
            after += 1;
        }
    }
}
