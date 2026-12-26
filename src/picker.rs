use crate::{
    editor::{self, Binding, Editor},
    sessions::{Entry, Preview},
};

enum Listing {
    Failed(String),
    Loading,
    Ready(Vec<Entry>),
}

pub enum Reaction {
    Chosen(String),
    Handled,
    Ignored,
}

pub struct Picker {
    command: String,
    cursor: usize,
    filter: Editor,
    listing: Listing,
    shown: Vec<usize>,
}

#[derive(serde::Serialize)]
pub struct Row<'picker> {
    #[serde(flatten)]
    entry: &'picker Entry,
    selected: bool,
    width: usize,
}

#[must_use]
pub fn picker(command: String) -> Picker {
    Picker {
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

pub fn paste(picker: &mut Picker, text: &str) {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    editor::insert(&mut picker.filter, &line);
    search(picker);
}

fn choose(picker: &Picker) -> Reaction {
    match selected(picker, picker.cursor) {
        Some(entry) => {
            let message = format!("{} {}", picker.command, entry.id);
            Reaction::Chosen(message)
        }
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
pub fn summary(picker: &Picker) -> Vec<String> {
    let (state, detail) = match &picker.listing {
        Listing::Failed(reason) => ("failed", reason.as_str()),
        Listing::Loading => ("loading", ""),
        Listing::Ready(_) => ("ready", ""),
    };
    vec![
        picker.command.clone(),
        state.to_owned(),
        editor::draft(&picker.filter).to_owned(),
        picker.shown.len().to_string(),
        entries(picker).len().to_string(),
        detail.to_owned(),
    ]
}

fn selected(picker: &Picker, index: usize) -> Option<&Entry> {
    let position = picker.shown.get(index)?;
    entries(picker).get(*position)
}

#[must_use]
pub fn row(picker: &Picker, index: usize, width: usize) -> Option<Row<'_>> {
    let entry = selected(picker, index)?;
    let row = Row {
        entry,
        selected: index == picker.cursor,
        width,
    };
    Some(row)
}
