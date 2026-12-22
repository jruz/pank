use crate::editor::Binding;
use crate::theme::Palette;
use crate::tool_log;
use ratatui::{Frame, text::Line};
use serde_json::Value;

#[derive(Default)]
pub struct History {
    pub expanded: bool,
    pub log: tool_log::History,
    pub mode: Mode,
    pub offset: u16,
    pub worker_expanded: bool,
    pub workers: Vec<tool_log::Snapshot>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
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
        Binding::ToggleOutput => {
            let value = if history.mode == Mode::Full {
                &mut history.worker_expanded
            } else {
                &mut history.expanded
            };
            *value = !*value;
        }
        Binding::Backspace
        | Binding::Cancel
        | Binding::ConfirmExit
        | Binding::Interrupt
        | Binding::StopJobs
        | Binding::StopWorkers
        | Binding::Exit
        | Binding::Delete
        | Binding::DeleteLineEnd
        | Binding::DeleteLineStart
        | Binding::DeleteWordLeft
        | Binding::DeleteWordRight
        | Binding::End
        | Binding::Home
        | Binding::Ignore
        | Binding::Insert
        | Binding::Left
        | Binding::Newline
        | Binding::Right
        | Binding::Steer
        | Binding::ToggleMouse
        | Binding::Submit
        | Binding::WordLeft
        | Binding::WordRight
        | Binding::CycleModel
        | Binding::Yank => return false,
    }
    true
}

fn custom_card(
    entry: &tool_log::Entry,
    history: &tool_log::History,
    expanded: bool,
    renderer: &mut crate::extensions::Renderer,
    colors: &Palette,
    width: usize,
) -> std::io::Result<Vec<Line<'static>>> {
    let args = serde_json::from_str::<Value>(&entry.arguments)?;
    let view = if expanded { "full" } else { "compact" };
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

fn append_card(lines: &mut Vec<Line<'static>>, result: std::io::Result<Vec<Line<'static>>>) {
    match result {
        Ok(rows) => lines.extend(rows),
        Err(error) => {
            let message = error.to_string();
            let line = Line::from(message);
            lines.push(line);
        }
    }
}

pub fn render(
    frame: &mut Frame<'_>,
    history: &History,
    offset: &mut u16,
    colors: &Palette,
    renderer: &mut crate::extensions::Renderer,
    interface: &mut crate::extensions::Renderer,
    status: &mut crate::extensions::Renderer,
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
    if history.mode == Mode::Full {
        let setting = crate::extensions::text(interface, &["worker-tool-limit"]);
        let Ok(limit) = setting.parse::<usize>() else {
            return;
        };
        let mode = if history.worker_expanded {
            "full"
        } else {
            "compact"
        };
        for worker in &history.workers {
            let tools = &worker.tools;
            let mut row = serde_json::json!({
                "label": "worker",
                "mode": mode,
                "arguments": worker.arguments,
                "settlement": worker.settlement,
                "result": worker.output,
            });
            if let Err(error) = crate::extensions::worker_context(status, &mut row) {
                let message = error.to_string();
                let line = Line::from(message);
                lines.push(line);
            }
            let header = crate::extensions::tool_card(renderer, &row, colors, width);
            append_card(&mut lines, header);
            for entry in tools.entries.iter().rev().take(limit) {
                let result = custom_card(
                    entry,
                    tools,
                    history.worker_expanded,
                    renderer,
                    colors,
                    width,
                );
                append_card(&mut lines, result);
            }
        }
    } else {
        for entry in history.log.entries.iter().rev() {
            if entry.arguments.is_empty() {
                let label = entry.label.clone();
                let notice = Line::from(label);
                lines.push(notice);
                continue;
            }
            let result = custom_card(
                entry,
                &history.log,
                history.expanded,
                renderer,
                colors,
                width,
            );
            append_card(&mut lines, result);
        }
    }
    if lines.is_empty() {
        let label = empty.to_string();
        let placeholder = Line::from(label);
        lines.push(placeholder);
    }
    crate::capabilities::render::overlay(frame, lines, offset, title, help, spacing);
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
