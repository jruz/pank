use crate::chat::Update;
use crate::editor::Binding;
use crossterm::event::MouseEventKind;
use serde_json::Value;

#[derive(Clone, Copy, Default)]
pub struct Scroll {
    pub anchor: usize,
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
            crate::tool_log::start(&mut view.tools.log, name, arguments);
        }
        Update::Tool(value) => crate::tool_log::label(&mut view.tools.log, value),
        Update::Finished(value) => crate::tool_log::finish(&mut view.tools.log, value),
    }
}

pub fn newline(view: &mut Transcript) {
    text(view, "\n");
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

pub fn scroll(view: &mut Transcript, binding: Binding, mouse: Option<MouseEventKind>) -> bool {
    if crate::modal::open(&view.tools) {
        return false;
    }
    let state = &mut view.scroll;
    let page = state.page.saturating_sub(1).max(1);
    let down = match (binding, mouse) {
        (_, Some(MouseEventKind::ScrollUp)) => {
            state.up = 3;
            return true;
        }
        (_, Some(MouseEventKind::ScrollDown)) => 3,
        (Binding::PageUp, _) => {
            state.up = page;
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
    if let Some(position) = &mut state.position {
        *position = position.saturating_add(down);
    }
    true
}
