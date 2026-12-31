use crate::editor::{Binding, Wheel};
use ratatui::layout;

#[derive(Clone, Copy, Default)]
pub struct Viewport {
    pub area: layout::Rect,
    pub limit: u16,
    pub offset: u16,
}

#[derive(Default)]
pub struct Feedback {
    entries: Vec<Entry>,
    viewport: Viewport,
}

enum Entry {
    Live(String),
    Preview(String),
    RefusalHint,
}

pub fn offset(feedback: &Feedback) -> u16 {
    feedback.viewport.offset
}

pub fn arrange(feedback: &mut Feedback, viewport: Viewport) {
    feedback.viewport = viewport;
}

pub fn reveal(feedback: &mut Feedback) {
    feedback.viewport.offset = 0;
}

pub fn clear(feedback: &mut Feedback) {
    feedback.entries.clear();
    reveal(feedback);
}

pub fn refusal_hint(feedback: &mut Feedback) {
    prepend_entry(feedback, Entry::RefusalHint);
}

pub fn lines(feedback: &Feedback, refusal_hint: &str) -> Vec<String> {
    feedback
        .entries
        .iter()
        .rev()
        .map(|entry| match entry {
            Entry::Live(text) | Entry::Preview(text) => text.as_str(),
            Entry::RefusalHint => refusal_hint,
        })
        .flat_map(str::lines)
        .map(str::to_owned)
        .collect()
}

pub fn clear_previews(feedback: &mut Feedback) {
    feedback
        .entries
        .retain(|entry| !matches!(entry, Entry::Preview(_)));
}

pub fn preview(feedback: &mut Feedback, text: &str) {
    let text = text.trim();
    if !text.is_empty() {
        let message = text.to_owned();
        let entry = Entry::Preview(message);
        prepend_entry(feedback, entry);
    }
}

pub fn prepend(feedback: &mut Feedback, text: &str) {
    let text = text.trim();
    if text.is_empty() {
        clear(feedback);
        return;
    }
    let message = text.to_owned();
    let entry = Entry::Live(message);
    prepend_entry(feedback, entry);
}

fn prepend_entry(feedback: &mut Feedback, entry: Entry) {
    feedback.entries.push(entry);
    reveal(feedback);
}

fn up(viewport: &mut Viewport, rows: u16) {
    viewport.offset = viewport.offset.saturating_sub(rows);
}

fn down(viewport: &mut Viewport, rows: u16) {
    viewport.offset = viewport.offset.saturating_add(rows).min(viewport.limit);
}

pub fn scroll(feedback: &mut Feedback, binding: Binding) -> bool {
    let viewport = &mut feedback.viewport;
    let page = viewport.area.height.saturating_sub(2).max(1);
    if matches!(binding, Binding::MessagesUp) {
        up(viewport, page);
        return true;
    }
    if matches!(binding, Binding::MessagesDown) {
        down(viewport, page);
        return true;
    }
    false
}

pub fn wheel(feedback: &mut Feedback, direction: Wheel, point: layout::Position) -> bool {
    let viewport = &mut feedback.viewport;
    if viewport.limit == 0 || !viewport.area.contains(point) {
        return false;
    }
    match direction {
        Wheel::Up(lines) => {
            let rows = lines.get();
            up(viewport, rows);
        }
        Wheel::Down(lines) => {
            let rows = lines.get();
            down(viewport, rows);
        }
    }
    true
}
