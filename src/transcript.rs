use crate::chat::Update;
use crate::context;
use crate::editor::Binding;
use crate::tool_log;
use crossterm::event::MouseEventKind;
use serde_json::Value;

#[derive(Clone, Copy, Default)]
pub struct Scroll {
    pub anchor: usize,
    pub below: bool,
    pub down: usize,
    pub page: usize,
    pub position: Option<usize>,
    pub seen: usize,
    pub up: usize,
}

#[derive(Clone, Eq, Hash, PartialEq)]
pub enum Delivery {
    Failed(String),
    Queued,
    Sending,
    Sent,
}

#[derive(Default)]
pub struct Transcript {
    pub queued: Vec<Row>,
    pub reasoning: bool,
    pub rows: Vec<Row>,
    pub scroll: Scroll,
    pub speaking: bool,
    pub tools: crate::modal::History,
}

#[derive(Clone, Eq, Hash, PartialEq)]
pub enum Row {
    Assistant(String),
    Notice(String),
    User(String, Delivery),
}

pub fn tool(log: &mut tool_log::History, update: Update) {
    match update {
        Update::Failed { call, output } => tool_log::fail(log, &call, output),
        Update::Finished { call, output } => tool_log::finish(log, &call, output),
        Update::Progress(change) => tool_log::progress(log, &change),
        Update::Started {
            arguments,
            call,
            name,
        } => tool_log::start(log, call, name, arguments),
        Update::Tool { call, label } => tool_log::label(log, &call, label),
        Update::Reasoning(_)
        | Update::Accepted
        | Update::Message
        | Update::Notice(_)
        | Update::Steered(_)
        | Update::Text(_) => {}
    }
}

pub fn append(view: &mut Transcript, row: Update) {
    match row {
        Update::Accepted => {
            accept(view);
            view.speaking = false;
        }
        Update::Reasoning(active) => view.reasoning = active,
        Update::Message => view.speaking = false,
        Update::Notice(text) => {
            let notice = Row::Notice(text);
            view.rows.push(notice);
            view.speaking = false;
        }
        Update::Steered(message) => {
            dequeue(view, &message);
            user(view, message, Delivery::Sending);
        }
        Update::Text(value) => speak(view, value),
        Update::Failed { .. }
        | Update::Finished { .. }
        | Update::Progress(_)
        | Update::Started { .. }
        | Update::Tool { .. } => tool(&mut view.tools.log, row),
    }
}

fn speak(view: &mut Transcript, value: String) {
    if value.is_empty() {
        return;
    }
    if view.speaking
        && let Some(Row::Assistant(last)) = view.rows.last_mut()
    {
        last.push_str(&value);
        return;
    }
    let assistant = Row::Assistant(value);
    view.rows.push(assistant);
    view.speaking = true;
}

pub fn user(view: &mut Transcript, value: String, delivery: Delivery) {
    let row = Row::User(value, delivery);
    view.rows.push(row);
}

pub fn queue(view: &mut Transcript, value: String) {
    let row = Row::User(value, Delivery::Queued);
    view.queued.push(row);
}

pub fn reset(view: &mut Transcript) {
    let queued = std::mem::take(&mut view.queued);
    *view = Transcript {
        queued,
        ..Transcript::default()
    };
}

pub fn unseen(view: &Transcript, scroll: &Scroll) -> Option<usize> {
    let replies = view
        .rows
        .iter()
        .skip(scroll.seen)
        .filter(|row| matches!(row, Row::Assistant(_)))
        .count();
    scroll.below.then_some(replies)
}

pub fn dequeue(view: &mut Transcript, value: &str) {
    let position = view
        .queued
        .iter()
        .position(|row| matches!(row, Row::User(text, _) if text == value));
    if let Some(index) = position {
        view.queued.remove(index);
    }
}

pub fn accept(view: &mut Transcript) {
    for row in &mut view.rows {
        if let Row::User(_, delivery) = row {
            *delivery = Delivery::Sent;
        }
    }
}

pub fn fail(view: &mut Transcript, reason: &str) -> bool {
    let mut failed = false;
    for row in &mut view.rows {
        if let Row::User(_, delivery @ Delivery::Sending) = row {
            let detail = reason.to_owned();
            *delivery = Delivery::Failed(detail);
            failed = true;
        }
    }
    failed
}

pub fn replay(items: &[Value], internal_role: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    for item in items {
        let Some(role) = item.get("role").and_then(Value::as_str) else {
            continue;
        };
        if role == internal_role {
            continue;
        }
        let Some(content) = item.get("content") else {
            continue;
        };
        let value = context::text(content);
        let row = match role {
            "assistant" if value.is_empty() => continue,
            "assistant" => Row::Assistant(value),
            "user" => Row::User(value, Delivery::Sent),
            _ => Row::Notice(format!("{role}: {value}\n")),
        };
        rows.push(row);
    }
    rows
}

pub fn scroll(view: &mut Transcript, binding: Binding, mouse: Option<MouseEventKind>) -> bool {
    if crate::modal::open(&view.tools) {
        return false;
    }
    let state = &mut view.scroll;
    let page = state.page.saturating_sub(1).max(1);
    let down = match (binding, mouse) {
        (_, Some(MouseEventKind::ScrollUp)) => {
            state.up += 3;
            return true;
        }
        (_, Some(MouseEventKind::ScrollDown)) => 3,
        (Binding::PageUp, _) => {
            state.up += page;
            return true;
        }
        (Binding::Bottom, _) => {
            state.position = None;
            return true;
        }
        (Binding::Top, _) => {
            state.anchor = 0;
            state.position = Some(0);
            return true;
        }
        (Binding::PageDown, _) => page,
        _ => return false,
    };
    state.down += down;
    true
}
