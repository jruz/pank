use crate::editor::Binding;
use crossterm::event::MouseEventKind;
use ratatui::layout;

const WHEEL_ROWS: u16 = 3;

#[derive(Clone, Copy, Default)]
pub struct Viewport {
    pub area: layout::Rect,
    pub limit: u16,
    pub offset: u16,
}

#[derive(Default)]
pub struct Feedback {
    pub text: String,
    pub viewport: Viewport,
}

pub fn reveal(feedback: &mut Feedback) {
    feedback.viewport.offset = 0;
}

pub fn clear(feedback: &mut Feedback) {
    feedback.text.clear();
    reveal(feedback);
}

pub fn prepend(feedback: &mut Feedback, text: &str) {
    let notice = text.trim();
    if notice.is_empty() {
        clear(feedback);
        return;
    }
    if !feedback.text.is_empty() {
        feedback.text.insert(0, '\n');
    }
    feedback.text.insert_str(0, notice);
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

pub fn wheel(feedback: &mut Feedback, kind: MouseEventKind, point: layout::Position) -> bool {
    let viewport = &mut feedback.viewport;
    if viewport.limit == 0 || !viewport.area.contains(point) {
        return false;
    }
    match kind {
        MouseEventKind::ScrollUp => up(viewport, WHEEL_ROWS),
        MouseEventKind::ScrollDown => down(viewport, WHEEL_ROWS),
        MouseEventKind::Down(_)
        | MouseEventKind::Up(_)
        | MouseEventKind::Drag(_)
        | MouseEventKind::Moved
        | MouseEventKind::ScrollLeft
        | MouseEventKind::ScrollRight => return false,
    }
    true
}
