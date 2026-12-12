use crate::editor::Binding;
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

pub fn notice(history: &mut History, detail: String) {
    let empty = String::new();
    let entry = Entry {
        arguments: String::new(),
        label: detail,
        output: Some(empty),
    };
    history.entries.push(entry);
}

fn active(history: &mut History) -> Option<&mut Entry> {
    history
        .entries
        .iter_mut()
        .rev()
        .find(|entry| entry.output.is_none())
}

pub fn label(history: &mut History, value: String) {
    if let Some(entry) = active(history)
        && !value.contains('\n')
    {
        entry.label = value;
    }
}

pub fn finish(history: &mut History, value: String) {
    if let Some(entry) = active(history) {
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

pub fn mode(history: &History) -> &'static str {
    match history.mode {
        Mode::Chat => "chat",
        Mode::Compact => "compact",
        Mode::Full => "full",
    }
}

pub fn handle(history: &mut History, binding: Binding) -> bool {
    match binding {
        Binding::Chat => show(history, Mode::Chat),
        Binding::Compact => show(history, Mode::Compact),
        Binding::Full => show(history, Mode::Full),
        _ if history.mode == Mode::Chat => return false,
        Binding::Up => history.offset = history.offset.saturating_sub(1),
        Binding::Down => history.offset = history.offset.saturating_add(1),
        Binding::PageUp => history.offset = history.offset.saturating_sub(10),
        Binding::PageDown => history.offset = history.offset.saturating_add(10),
        Binding::Top => history.offset = 0,
        Binding::Bottom => history.offset = u16::MAX,
        Binding::Backspace
        | Binding::Cancel
        | Binding::ConfirmExit
        | Binding::Interrupt
        | Binding::StopJobs
        | Binding::Exit
        | Binding::Delete
        | Binding::End
        | Binding::Home
        | Binding::Ignore
        | Binding::Insert
        | Binding::Left
        | Binding::Newline
        | Binding::Right
        | Binding::Steer
        | Binding::WorkerSteer
        | Binding::Submit => return false,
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

fn heading(entry: &Entry, mode: Mode, colors: &crate::theme::Palette) -> Line<'static> {
    let name = &entry.label;
    if let Ok(args) = serde_json::from_str::<Value>(&entry.arguments)
        && let Some(command) = args.get("command").and_then(Value::as_str)
    {
        let mut line = Line::from(format!("{name}  ")).cyan();
        let preview = if mode == Mode::Compact {
            summary(entry)
        } else {
            command.to_owned()
        };
        let highlighted = crate::highlight::command(&preview, colors);
        for span in highlighted.spans {
            let token = span.content.into_owned();
            let owned = ratatui::text::Span::styled(token, span.style);
            line.push_span(owned);
        }
        return line;
    }
    let detail = if mode == Mode::Full {
        entry.arguments.clone()
    } else {
        summary(entry)
    };
    Line::from(format!("{name}  {detail}")).cyan()
}

pub fn render(frame: &mut Frame<'_>, history: &mut History, colors: &crate::theme::Palette) {
    let title = match history.mode {
        Mode::Chat => return,
        Mode::Compact => " Tools \u{b7} compact ",
        Mode::Full => " Tools \u{b7} full ",
    };
    let mut lines = Vec::new();
    for entry in history.entries.iter().rev() {
        let name = &entry.label;
        if entry.arguments.is_empty() {
            let value = name.as_str();
            let notice = Line::from(value).yellow();
            lines.push(notice);
            continue;
        }
        let heading = heading(entry, history.mode, colors);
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
        .title_bottom(" \u{2191}\u{2193} scroll \u{b7} Alt+O toggle \u{b7} Esc close ");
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
