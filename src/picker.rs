use crate::{
    editor::{self, Binding, Editor},
    sessions::{Entry, Preview},
};

enum Listing {
    Failed(String),
    Loading,
    Ready(Vec<Entry>),
}

#[derive(Clone, Copy, Debug)]
pub enum Intent {
    Reference,
    Resume,
}

#[derive(Debug)]
pub struct Selection {
    pub id: String,
    pub intent: Intent,
}

pub enum Reaction {
    Chosen(Selection),
    Handled,
    Ignored,
}

pub struct Picker {
    command: String,
    cursor: usize,
    filter: Editor,
    intent: Intent,
    listing: Listing,
    shown: Vec<usize>,
}

use pank_gleam::contracts::context::{self, Card, Heading, Overlay};

#[must_use]
pub fn picker(intent: Intent, command: String) -> Picker {
    Picker {
        intent,
        command,
        cursor: 0,
        filter: Editor::default(),
        listing: Listing::Loading,
        shown: Vec::new(),
    }
}

fn entries(picker: &Picker) -> &[Entry] {
    match &picker.listing {
        Listing::Ready(entries) => entries,
        Listing::Failed(_) | Listing::Loading => &[],
    }
}

fn matches(entry: &Entry, filter: &str) -> bool {
    let (Preview::Damaged(text) | Preview::Text(text)) = &entry.preview;
    let content = format!("{} {text}", entry.id).to_lowercase();
    filter.split_whitespace().all(|word| content.contains(word))
}

fn search(picker: &mut Picker) {
    let filter = editor::draft(&picker.filter).to_lowercase();
    picker.shown = entries(picker)
        .iter()
        .enumerate()
        .filter(|(_, entry)| matches(entry, &filter))
        .map(|(index, _)| index)
        .collect();
    picker.cursor = 0;
}

pub fn fill(picker: &mut Picker, listing: Result<Vec<Entry>, String>) {
    picker.listing = match listing {
        Ok(entries) => Listing::Ready(entries),
        Err(reason) => Listing::Failed(reason),
    };
    search(picker);
}

pub fn searching(picker: &Picker) -> bool {
    !editor::draft(&picker.filter).is_empty()
}

pub fn paste(picker: &mut Picker, text: &str) {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    editor::insert(&mut picker.filter, &line);
    search(picker);
}

fn choose(picker: &Picker) -> Reaction {
    match selected(picker, picker.cursor) {
        Some(entry) => Reaction::Chosen(Selection {
            intent: picker.intent,
            id: entry.id.clone(),
        }),
        None => Reaction::Handled,
    }
}

pub fn handle(picker: &mut Picker, binding: Binding, key: &str) -> Reaction {
    if matches!(binding, Binding::Submit) {
        return choose(picker);
    }
    let edits = matches!(
        binding,
        Binding::Backspace | Binding::DeleteLineStart | Binding::DeleteWordLeft | Binding::Insert
    );
    if !edits {
        return Reaction::Ignored;
    }
    editor::handle(&mut picker.filter, binding, key);
    search(picker);
    Reaction::Handled
}

fn last(picker: &Picker) -> usize {
    picker.shown.len().saturating_sub(1)
}

pub fn shift(picker: &mut Picker, up: usize, down: usize) {
    let lowered = picker.cursor.saturating_sub(up) + down;
    let limit = last(picker);
    picker.cursor = lowered.min(limit);
}

pub fn first(picker: &mut Picker) {
    picker.cursor = 0;
}

pub fn end(picker: &mut Picker) {
    picker.cursor = last(picker);
}

#[must_use]
pub fn cursor(picker: &Picker) -> usize {
    picker.cursor
}

#[must_use]
pub fn count(picker: &Picker) -> usize {
    picker.shown.len()
}

#[must_use]
fn selected(picker: &Picker, index: usize) -> Option<&Entry> {
    let position = picker.shown.get(index)?;
    entries(picker).get(*position)
}

#[must_use]
pub fn overlay(picker: &Picker, width: usize, now: u64) -> Overlay {
    let listing = match &picker.listing {
        Listing::Failed(reason) => {
            let detail = reason.replace('\n', " ");
            context::Listing::Failed(detail)
        }
        Listing::Loading => context::Listing::Loading,
        Listing::Ready(_) => context::Listing::Ready,
    };
    let heading = Heading::Sessions {
        command: picker.command.clone(),
        filter: editor::draft(&picker.filter).to_owned(),
        shown: picker.shown.len(),
        total: entries(picker).len(),
        listing,
    };
    let cards = (0..count(picker))
        .filter_map(|index| {
            let entry = selected(picker, index)?;
            let (damaged, text) = match &entry.preview {
                Preview::Damaged(reason) => (true, reason),
                Preview::Text(value) => (false, value),
            };
            Some(Card::Saved {
                id: entry.id.clone(),
                age: now.saturating_sub(entry.active),
                selected: index == picker.cursor,
                damaged,
                text: text.clone(),
            })
        })
        .collect();
    Overlay {
        heading,
        width,
        cards,
    }
}
