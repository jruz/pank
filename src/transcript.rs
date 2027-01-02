use crate::chat::Update;
use crate::context;
use crate::delay::Delay;
use crate::editor::{Binding, Wheel};
use crate::tool_log;
use serde_json::Value;

#[derive(Clone, Copy, Default)]
pub struct Scroll {
    pub anchor: usize,
    pub below: bool,
    pub down: usize,
    pub incoming: Option<usize>,
    pub page: usize,
    pub position: Option<usize>,
    pub reading: bool,
    pub seen: usize,
    pub up: usize,
}

#[derive(Clone, Eq, Hash, PartialEq)]
pub enum Delivery {
    Cancelled,
    Failed(String),
    Queued,
    Refused(String),
    Sending,
    Sent,
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub enum StreamState {
    #[default]
    Idle,
    Started,
    Streaming,
}

#[derive(Default)]
pub struct Transcript {
    pub delay: Option<Delay>,
    pub queued: Vec<Row>,
    pub reasoning: bool,
    pub received: Option<u64>,
    pub rows: Vec<Row>,
    pub scroll: Scroll,
    pub stream: StreamState,
    pub tools: crate::modal::History,
}

#[derive(Clone, Eq, Hash, PartialEq)]
pub enum Row {
    Assistant(String),
    Cards(Vec<pank_gleam::contracts::chat::Node>),
    Compaction(String),
    Notice(String),
    Preview(Box<Self>),
    User(String, Delivery),
}

pub fn preview(view: &mut Transcript, row: Row) {
    let row = Box::new(row);
    let preview = Row::Preview(row);
    view.rows.push(preview);
}

pub fn clear_previews(view: &mut Transcript) {
    let live = |row: &Row| !matches!(row, Row::Preview(_));
    let scroll = &mut view.scroll;
    for index in [&mut scroll.anchor, &mut scroll.seen] {
        *index -= view
            .rows
            .iter()
            .take(*index)
            .filter(|row| !live(row))
            .count();
    }
    view.rows.retain(live);
}

pub fn tool(log: &mut tool_log::History, update: Update) {
    match update {
        Update::Failed { call, output } => tool_log::fail(log, &call, output),
        Update::Edited {
            call,
            output,
            lines,
        } => tool_log::edited(log, &call, output, lines),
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
        | Update::Discarded(_)
        | Update::MessageEnd
        | Update::MessageStart
        | Update::MessageUpdate(_)
        | Update::Notice(_)
        | Update::Resumed
        | Update::SteeredCards(_)
        | Update::Steered(_)
        | Update::Switched(_)
        | Update::Waiting(_) => {}
    }
}

pub fn append(view: &mut Transcript, row: Update) {
    match row {
        Update::Accepted => {
            accept(view);
            view.delay = None;
            view.stream = StreamState::Idle;
        }
        Update::Discarded(messages) => {
            for text in messages.iter().rev() {
                discard(view, text);
            }
            view.stream = StreamState::Idle;
        }
        Update::Reasoning(active) => view.reasoning = active,
        Update::MessageStart => view.stream = StreamState::Started,
        Update::MessageUpdate(value) => speak(view, value),
        Update::MessageEnd => view.stream = StreamState::Idle,
        Update::Notice(text) => {
            let notice = Row::Compaction(text);
            view.rows.push(notice);
            view.stream = StreamState::Idle;
        }
        Update::Resumed => view.delay = None,
        Update::SteeredCards(rows) => {
            let cards = Row::Cards(rows);
            view.rows.push(cards);
        }
        Update::Steered(message) => {
            dequeue(view, &message);
            user(view, message, Delivery::Sending);
        }
        Update::Switched(_) => {}
        Update::Waiting(delay) => {
            view.reasoning = false;
            view.delay = Some(delay);
        }
        Update::Failed { .. }
        | Update::Edited { .. }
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
    match view.stream {
        StreamState::Idle => {}
        StreamState::Started => {
            if view.scroll.position.is_none() && !view.scroll.reading {
                view.scroll.incoming = Some(view.rows.len());
            }
            let assistant = Row::Assistant(value);
            view.rows.push(assistant);
            view.stream = StreamState::Streaming;
        }
        StreamState::Streaming => {
            if let Some(Row::Assistant(last)) = view
                .rows
                .iter_mut()
                .rev()
                .find(|row| !matches!(row, Row::Preview(_)))
            {
                last.push_str(&value);
            }
        }
    }
}

fn discard(view: &mut Transcript, message: &str) {
    let position = view
        .rows
        .iter()
        .rposition(|row| matches!(row, Row::Assistant(text) if text == message));
    if let Some(index) = position {
        view.rows.remove(index);
    }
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
    let detail = reason.to_owned();
    let failure = Delivery::Failed(detail);
    settle(view, &failure)
}

pub fn settle(view: &mut Transcript, outcome: &Delivery) -> bool {
    let mut failed = false;
    for row in &mut view.rows {
        if let Row::User(_, delivery @ Delivery::Sending) = row {
            delivery.clone_from(outcome);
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
        if role == "user"
            && let Some(cards) = item.get("display_badges")
        {
            let saved = cards.clone();
            let row = match serde_json::from_value(saved) {
                Ok(badges) => Row::Cards(badges),
                Err(error) => {
                    let text = format!("Invalid saved notice: {error}");
                    Row::Notice(text)
                }
            };
            rows.push(row);
            continue;
        }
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

pub fn wheel(view: &mut Transcript, direction: Wheel) {
    view.scroll.incoming = None;
    match direction {
        Wheel::Up(lines) => view.scroll.up += std::num::NonZeroUsize::from(lines).get(),
        Wheel::Down(lines) => view.scroll.down += std::num::NonZeroUsize::from(lines).get(),
    }
}

fn message(row: &Row) -> bool {
    matches!(row, Row::User(..) | Row::Assistant(_))
}

fn jump(rows: &[Row], state: &mut Scroll, binding: Binding) {
    let current = state.anchor.min(rows.len());
    let target = if binding == Binding::ToggleFocus {
        rows.iter()
            .rposition(|row| matches!(row, Row::Assistant(_)))
            .or_else(|| rows.iter().rposition(message))
    } else if binding == Binding::PreviousMessage {
        rows.iter().take(current).rposition(message)
    } else if binding == Binding::NextMessage {
        rows.iter()
            .enumerate()
            .skip(current + 1)
            .find_map(|(index, row)| message(row).then_some(index))
    } else if binding == Binding::Top {
        rows.iter().position(message)
    } else {
        rows.iter().rposition(message)
    };
    if let Some(index) = target {
        state.anchor = index;
        state.position = Some(0);
        state.up = 0;
        state.down = 0;
    }
}

pub fn scroll(view: &mut Transcript, binding: Binding) -> bool {
    if crate::modal::open(&view.tools) {
        return false;
    }
    let state = &mut view.scroll;
    let page = state.page.saturating_sub(1).max(1);
    if binding == Binding::ToggleFocus {
        state.reading = !state.reading;
        state.position = None;
        state.up = 0;
        state.down = 0;
        if state.reading {
            jump(&view.rows, state, binding);
        }
    } else if state.reading
        && matches!(
            binding,
            Binding::PreviousMessage | Binding::NextMessage | Binding::Top | Binding::Bottom
        )
    {
        jump(&view.rows, state, binding);
    } else if state.reading && binding == Binding::Up {
        state.up += 1;
    } else if state.reading && binding == Binding::Down {
        state.down += 1;
    } else if binding == Binding::HalfPageUp {
        state.up += state.page.div_ceil(2);
    } else if binding == Binding::HalfPageDown {
        state.down += state.page.div_ceil(2);
    } else if binding == Binding::PageUp {
        state.up += page;
    } else if binding == Binding::PageDown {
        state.down += page;
    } else if binding == Binding::Bottom {
        state.up = 0;
        state.down = 0;
        state.position = None;
    } else if binding == Binding::Top {
        state.anchor = 0;
        state.position = Some(0);
    } else {
        return false;
    }
    state.incoming = None;
    true
}
