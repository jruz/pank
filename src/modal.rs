use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::{
    Frame,
    layout::Margin,
    style::Stylize as _,
    text::Line,
    widgets::{Block, Clear, Paragraph, Wrap},
};
use serde_json::Value;
use std::collections::HashMap;

struct Entry {
    arguments: String,
    label: String,
    output: Option<String>,
}

#[derive(Default)]
pub struct History {
    entries: Vec<Entry>,
    mode: Mode,
    offset: u16,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Chat,
    Compact,
    Full,
}

pub fn start(history: &mut History, label: String, arguments: String) {
    let entry = Entry {
        arguments,
        label,
        output: None,
    };
    history.entries.push(entry);
}

pub fn label(history: &mut History, value: String) {
    if let Some(entry) = history.entries.last_mut()
        && !value.contains('\n')
    {
        entry.label = value;
    }
}

pub fn finish(history: &mut History, value: String) {
    if let Some(entry) = history.entries.last_mut()
        && entry.output.is_none()
    {
        entry.output = Some(value);
    }
}

pub fn replay(history: &mut History, items: &[Value]) {
    let mut results = HashMap::new();
    for item in items {
        if let (Some(id), Some(output)) = (
            item.get("call_id").and_then(Value::as_str),
            item.get("output").and_then(Value::as_str),
        ) {
            results.insert(id, output);
        }
    }
    for item in items {
        if item.get("type").and_then(Value::as_str) != Some("function_call") {
            continue;
        }
        if let (Some(id), Some(name), Some(arguments)) = (
            item.get("call_id").and_then(Value::as_str),
            item.get("name").and_then(Value::as_str),
            item.get("arguments").and_then(Value::as_str),
        ) {
            let entry = Entry {
                arguments: arguments.to_owned(),
                label: name.to_owned(),
                output: results.get(id).map(|value| (*value).to_owned()),
            };
            history.entries.push(entry);
        }
    }
}

fn show(history: &mut History, mode: Mode) {
    history.mode = mode;
    history.offset = 0;
}

pub fn toggle(history: &mut History) {
    let mode = if history.mode == Mode::Chat {
        Mode::Compact
    } else {
        Mode::Chat
    };
    show(history, mode);
}

pub fn command(history: &mut History, value: &str) -> bool {
    match value.trim() {
        "/tools 0" => show(history, Mode::Chat),
        "/tools" | "/tools 1" => show(history, Mode::Compact),
        "/tools 2" => show(history, Mode::Full),
        "/toggle-tools" => toggle(history),
        _ => return false,
    }
    true
}

pub fn handle(history: &mut History, event: &Event) -> bool {
    let Event::Key(key) = event else {
        return false;
    };
    if key.kind == KeyEventKind::Release {
        return false;
    }
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Char('0') if control => show(history, Mode::Chat),
        KeyCode::Char('1') if control => show(history, Mode::Compact),
        KeyCode::Char('2') if control => show(history, Mode::Full),
        KeyCode::Char('o') if key.modifiers.contains(KeyModifiers::ALT) => toggle(history),
        _ if history.mode == Mode::Chat => return false,
        KeyCode::Esc => show(history, Mode::Chat),
        KeyCode::Up => history.offset = history.offset.saturating_sub(1),
        KeyCode::Down => history.offset = history.offset.saturating_add(1),
        KeyCode::PageUp => history.offset = history.offset.saturating_sub(10),
        KeyCode::PageDown => history.offset = history.offset.saturating_add(10),
        KeyCode::Home => history.offset = 0,
        KeyCode::End => history.offset = u16::MAX,
        KeyCode::Backspace
        | KeyCode::Enter
        | KeyCode::Left
        | KeyCode::Right
        | KeyCode::Tab
        | KeyCode::BackTab
        | KeyCode::Delete
        | KeyCode::Insert
        | KeyCode::F(_)
        | KeyCode::Char(_)
        | KeyCode::Null
        | KeyCode::CapsLock
        | KeyCode::ScrollLock
        | KeyCode::NumLock
        | KeyCode::PrintScreen
        | KeyCode::Pause
        | KeyCode::Menu
        | KeyCode::KeypadBegin
        | KeyCode::Media(_)
        | KeyCode::Modifier(_) => return false,
    }
    true
}

fn summary(entry: &Entry) -> String {
    let args = &entry.arguments;
    let value = match serde_json::from_str::<Value>(args) {
        Ok(value) => value,
        Err(error) => return format!("Invalid arguments: {error}"),
    };
    for field in ["command", "path"] {
        if let Some(text) = value.get(field).and_then(Value::as_str) {
            return text
                .lines()
                .take(1)
                .flat_map(str::chars)
                .take(100)
                .collect();
        }
    }
    args.chars().take(100).collect()
}

pub fn render(frame: &mut Frame<'_>, history: &mut History) {
    let title = match history.mode {
        Mode::Chat => return,
        Mode::Compact => " Tools \u{b7} compact ",
        Mode::Full => " Tools \u{b7} full ",
    };
    let mut lines = Vec::new();
    for entry in history.entries.iter().rev() {
        let name = &entry.label;
        let detail = if history.mode == Mode::Full {
            entry.arguments.clone()
        } else {
            summary(entry)
        };
        let heading = Line::from(format!("{name}  {detail}")).cyan();
        lines.push(heading);
        if history.mode == Mode::Full {
            if let Some(value) = &entry.output {
                let output = value.lines().map(Line::from);
                lines.extend(output);
            } else {
                let pending = Line::from("Pending");
                lines.push(pending);
            }
        }
    }
    if lines.is_empty() {
        let empty = Line::from("No tool calls yet");
        lines.push(empty);
    }
    let margin = Margin {
        horizontal: 2,
        vertical: 1,
    };
    let area = frame.area().inner(margin);
    let border = Block::bordered()
        .title(title)
        .title_bottom(" \u{2191}\u{2193} scroll \u{b7} Esc close ");
    let pane = Paragraph::new(lines)
        .block(border)
        .wrap(Wrap { trim: false });
    let count = pane.line_count(area.width);
    let height = usize::from(area.height);
    let last = count.saturating_sub(height);
    let bounded = usize::from(history.offset).min(last);
    let Ok(offset) = u16::try_from(bounded) else {
        let notice = Paragraph::new("Invalid tool scroll position");
        frame.render_widget(notice, area);
        return;
    };
    history.offset = offset;
    let visible = pane.scroll((history.offset, 0));
    frame.render_widget(Clear, area);
    frame.render_widget(visible, area);
}

pub fn open(history: &History) -> bool {
    history.mode != Mode::Chat
}
