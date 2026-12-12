use crate::editor::Binding;
use crate::theme::Palette;
use ratatui::{Frame, text::Line};
use serde_json::Value;
use std::collections::HashMap;

struct Entry {
    arguments: String,
    elapsed: Option<std::time::Duration>,
    label: String,
    live: bool,
    output: Option<String>,
    started: Option<std::time::Instant>,
}

#[derive(Default)]
pub struct History {
    entries: Vec<Entry>,
    jobs: std::collections::BTreeMap<String, String>,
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

#[derive(serde::Serialize)]
struct ToolEvent<'entry> {
    arguments: Value,
    elapsed: Option<f32>,
    jobs: Option<&'entry std::collections::BTreeMap<String, String>>,
    label: &'entry str,
    live: bool,
    mode: &'static str,
    raw: &'entry str,
    result: Option<&'entry str>,
    width: usize,
}

pub fn start(history: &mut History, label: String, arguments: String) {
    let now = std::time::Instant::now();
    let entry = Entry {
        elapsed: None,
        started: Some(now),
        live: true,
        arguments,
        label,
        output: None,
    };
    history.entries.push(entry);
}

pub fn notice(history: &mut History, detail: String) {
    let empty = String::new();
    let entry = Entry {
        elapsed: None,
        started: None,
        live: true,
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
        entry.elapsed = entry.started.map(|time| time.elapsed());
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
                elapsed: None,
                started: None,
                live: false,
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
        | Binding::ToggleMouse
        | Binding::WorkerSteer
        | Binding::Submit => return false,
    }
    true
}

pub async fn refresh(history: &mut History, registry: &pank::jobs::Registry) {
    if open(history) {
        history.jobs = pank::jobs::outcomes(registry).await;
    }
}

fn custom_card(
    entry: &Entry,
    history: &History,
    renderer: &mut crate::extensions::Renderer,
    colors: &Palette,
    width: usize,
) -> std::io::Result<Vec<Line<'static>>> {
    let args = serde_json::from_str::<Value>(&entry.arguments)?;
    let view = mode(history);
    let elapsed = entry
        .elapsed
        .or_else(|| entry.started.map(|time| time.elapsed()))
        .map(|duration| duration.as_secs_f32());
    let jobs = entry.live.then_some(&history.jobs);
    let tool = ToolEvent {
        arguments: args,
        elapsed,
        jobs,
        label: &entry.label,
        live: entry.live,
        mode: view,
        raw: &entry.arguments,
        result: entry.output.as_deref(),
        width,
    };
    let event = serde_json::to_value(tool)?;
    crate::extensions::tool_card(renderer, &event, colors, width)
}

pub fn render(
    frame: &mut Frame<'_>,
    history: &mut History,
    colors: &Palette,
    renderer: &mut crate::extensions::Renderer,
) {
    if !open(history) {
        return;
    }
    let name = mode(history);
    let layout = crate::extensions::text(renderer, &[name]);
    let fields = layout.lines().collect::<Vec<_>>();
    let [title, help, empty, spacing] = fields.as_slice() else {
        return;
    };
    let mut lines = Vec::new();
    let width = usize::from(frame.area().width).saturating_sub(6);
    for entry in history.entries.iter().rev() {
        if entry.arguments.is_empty() {
            let label = entry.label.clone();
            let notice = Line::from(label);
            lines.push(notice);
            continue;
        }
        let result = custom_card(entry, history, renderer, colors, width);
        match result {
            Ok(rows) => lines.extend(rows),
            Err(error) => {
                let message = error.to_string();
                let line = Line::from(message);
                lines.push(line);
            }
        }
    }
    if lines.is_empty() {
        let label = empty.to_string();
        let placeholder = Line::from(label);
        lines.push(placeholder);
    }
    crate::capabilities::render::overlay(frame, lines, &mut history.offset, title, help, spacing);
}

pub fn wheel(history: &mut History, kind: crossterm::event::MouseEventKind) {
    use crossterm::event::MouseEventKind;
    match kind {
        MouseEventKind::ScrollUp => history.offset = history.offset.saturating_sub(3),
        MouseEventKind::ScrollDown => history.offset = history.offset.saturating_add(3),
        MouseEventKind::Down(_)
        | MouseEventKind::Up(_)
        | MouseEventKind::Drag(_)
        | MouseEventKind::Moved
        | MouseEventKind::ScrollLeft
        | MouseEventKind::ScrollRight => {}
    }
}

pub fn open(history: &History) -> bool {
    history.mode != Mode::Chat
}
