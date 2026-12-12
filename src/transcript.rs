use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, MouseEventKind};
use pank::chat::Update;
use serde_json::Value;

#[derive(Default)]
pub struct Scroll {
    pub page: usize,
    pub position: Option<usize>,
    pub up: usize,
}

#[derive(Default)]
pub struct Transcript {
    pub rows: Vec<Row>,
    pub scroll: Scroll,
    pub tools: crate::modal::History,
}

#[derive(Clone)]
pub enum Row {
    Assistant(String),
    Notice(String),
    User(String),
}

pub fn append(view: &mut Transcript, row: Update) {
    match row {
        Update::Steered(message) => user(view, &message),
        Update::Text(value) => {
            if let Some(Row::Assistant(last)) = view.rows.last_mut() {
                last.push_str(&value);
            } else {
                let assistant = Row::Assistant(value);
                view.rows.push(assistant);
            }
        }
        Update::Started { arguments, name } => {
            crate::modal::start(&mut view.tools, name, arguments);
        }
        Update::Tool(value) => crate::modal::label(&mut view.tools, value),
        Update::Finished(value) => crate::modal::finish(&mut view.tools, value),
    }
}

pub fn text(view: &mut Transcript, value: &str) {
    if let Some(Row::Notice(last)) = view.rows.last_mut() {
        last.push_str(value);
    } else {
        let owned = value.to_owned();
        let notice = Row::Notice(owned);
        view.rows.push(notice);
    }
}

pub fn user(view: &mut Transcript, value: &str) {
    let owned = value.to_owned();
    let row = Row::User(owned);
    view.rows.push(row);
}

fn message(content: &Value) -> String {
    if let Some(value) = content.as_str() {
        return value.to_owned();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part.get("text")?.as_str())
        .collect()
}

pub fn replay(items: &[Value]) -> Vec<Row> {
    let mut rows = Vec::new();
    for item in items {
        let Some(role) = item.get("role").and_then(Value::as_str) else {
            continue;
        };
        let Some(content) = item.get("content") else {
            continue;
        };
        let value = message(content);
        let row = match role {
            "assistant" => Row::Assistant(value),
            "user" => Row::User(value),
            _ => Row::Notice(format!("{role}: {value}\n")),
        };
        rows.push(row);
    }
    rows
}

pub fn scroll(view: &mut Transcript, event: &Event) -> bool {
    if crate::modal::open(&view.tools) {
        return false;
    }
    let state = &mut view.scroll;
    let page = state.page.saturating_sub(1).max(1);
    let down = match event {
        Event::Mouse(mouse) if mouse.kind == MouseEventKind::ScrollUp => {
            state.up = 3;
            return true;
        }
        Event::Mouse(mouse) if mouse.kind == MouseEventKind::ScrollDown => 3,
        Event::Key(key) if key.kind != KeyEventKind::Release => {
            if key.code == KeyCode::PageUp {
                state.up = page;
                return true;
            }
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::End {
                state.position = None;
                return true;
            }
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Home {
                state.position = Some(0);
                return true;
            }
            if key.code != KeyCode::PageDown {
                return false;
            }
            page
        }
        Event::FocusGained
        | Event::FocusLost
        | Event::Mouse(_)
        | Event::Key(_)
        | Event::Paste(_)
        | Event::Resize(..) => return false,
    };
    if let Some(position) = &mut state.position {
        *position = position.saturating_add(down);
    }
    true
}
