use crate::editor::Binding;
use crate::theme::Palette;
use ratatui::{
    Frame,
    layout::Margin,
    style::Stylize as _,
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph, Wrap},
};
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

fn status(value: &str, colors: &Palette) -> Span<'static> {
    match value {
        "running" => Span::raw("\u{25cf} ").fg(colors.number),
        "exit status: 0" => Span::raw("\u{2713} ").fg(colors.string),
        _ => Span::raw("\u{2717} ").red(),
    }
}

fn program(lines: &mut Vec<Line<'static>>, source: &str, scheme: bool, colors: &Palette) {
    for row in source.lines() {
        let code = if scheme {
            crate::highlight::scheme(row, colors)
        } else {
            crate::highlight::command(row, colors)
        };
        let mut line = Line::from("  ").bg(colors.code);
        for span in code.spans {
            let token = span.content.into_owned();
            let owned = Span::styled(token, span.style);
            line.push_span(owned);
        }
        lines.push(line);
    }
}

fn heading(entry: &Entry, args: &Value, colors: &Palette) -> Line<'static> {
    let mut line = Line::default().bg(colors.panel);
    let icon = match &entry.output {
        None => status("running", colors),
        Some(value) if value.starts_with("Tool failed:") || value == "Cancelled" => {
            status("failed", colors)
        }
        Some(_) if args.get("action").is_some() => Span::raw("\u{25b8} ").fg(colors.accent),
        Some(value) if entry.label == "shell" && value.starts_with('{') => {
            match serde_json::from_str::<Value>(value) {
                Ok(data) if data.get("status").and_then(Value::as_i64) == Some(0) => {
                    status("exit status: 0", colors)
                }
                Ok(_) => status("failed", colors),
                Err(error) => Span::raw(format!("Invalid shell result: {error} ")).red(),
            }
        }
        Some(_) => status("exit status: 0", colors),
    };
    line.push_span(icon);
    let label = entry.label.clone();
    let name = Span::raw(label).bold().fg(colors.accent);
    line.push_span(name);
    if let Some(path) = args.get("path").and_then(Value::as_str) {
        line.push_span(format!("  {path}"));
    } else if let Some(action) = args.get("action").and_then(Value::as_str) {
        line.push_span(format!("  {action}"));
    } else if args.get("source").is_none() && args.get("command").is_none() {
        let text = entry.arguments.chars().take(100).collect::<String>();
        line.push_span(format!("  {text}"));
    } else if let Some(command) = args.get("command").and_then(Value::as_str)
        && !command.contains('\n')
    {
        line.push_span("  ");
        let code = crate::highlight::command(command, colors);
        for span in code.spans {
            let token = span.content.into_owned();
            let owned = Span::styled(token, span.style);
            line.push_span(owned);
        }
    } else {
        line.push_span("  ");
    }
    if let Some(duration) = entry
        .elapsed
        .or_else(|| entry.started.map(|time| time.elapsed()))
    {
        let seconds = duration.as_secs_f32();
        let time = Span::raw(format!("  {seconds:.1}s")).fg(colors.muted);
        line.push_span(time);
    }
    line
}

fn commands(
    lines: &mut Vec<Line<'static>>,
    entry: &Entry,
    args: &Value,
    history: &History,
    colors: &Palette,
) {
    let single = args.get("command").into_iter();
    let batch = args
        .get("commands")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    let mut reports = entry
        .output
        .iter()
        .flat_map(|output| output.lines())
        .filter(|row| row.starts_with("Job ") || row.starts_with("Job launch failed"));
    for command in single.chain(batch).filter_map(Value::as_str) {
        if let Some(report) = reports.next()
            && let Some((id, _)) = report.split_once(" [running]: ")
        {
            let mut line = Line::default();
            if entry.live
                && let Some(outcome) = history.jobs.get(id)
            {
                let icon = status(outcome, colors);
                line.push_span(icon);
                line.push_span(format!("{id}  {outcome}"));
            } else {
                line.push_span(format!("{id}  at launch"));
            }
            lines.push(line);
        }
        if args.get("action").is_some() || command.contains('\n') {
            program(lines, command, false, colors);
        }
    }
}

fn output(lines: &mut Vec<Line<'static>>, entry: &Entry, args: &Value, colors: &Palette) {
    let Some(value) = &entry.output else {
        return;
    };
    if entry.live
        && matches!(
            args.get("action").and_then(Value::as_str),
            Some("start" | "start_batch")
        )
        && value.starts_with("Job ")
        && !value.contains("Job launch failed")
    {
        return;
    }
    let label = Line::from("  \u{2500}\u{2500} Result").fg(colors.muted);
    lines.push(label);
    if entry.label == "shell"
        && let Ok(result) = serde_json::from_str::<Value>(value)
        && let Some(exit) = result.get("status")
    {
        let exit_line = Line::from(format!("  Exit {exit}")).fg(colors.number);
        lines.push(exit_line);
        for field in ["stdout", "stderr"] {
            if let Some(text) = result.get(field).and_then(Value::as_str) {
                for row in text.lines() {
                    let line = Line::from(format!("  {row}"));
                    lines.push(if field == "stderr" { line.red() } else { line });
                }
            }
        }
        return;
    }
    for row in value.lines() {
        let line = Line::from(format!("  {row}"));
        lines.push(line);
    }
}

fn card(
    lines: &mut Vec<Line<'static>>,
    entry: &Entry,
    history: &History,
    colors: &Palette,
    layout: &str,
) {
    if entry.arguments.is_empty() {
        let label = entry.label.clone();
        let notice = Line::from(label).fg(colors.number);
        lines.push(notice);
        return;
    }
    let args = match serde_json::from_str::<Value>(&entry.arguments) {
        Ok(args) => args,
        Err(error) => {
            let notice = Line::from(format!("Invalid arguments: {error}"));
            lines.push(notice);
            return;
        }
    };
    for section in layout.split_whitespace() {
        match section {
            "summary" => {
                let title = heading(entry, &args, colors);
                lines.push(title);
            }
            "commands" => commands(lines, entry, &args, history, colors),
            "paths" => {
                if let Some(paths) = args.get("paths").and_then(Value::as_array) {
                    for path in paths.iter().filter_map(Value::as_str) {
                        let line = Line::from(format!("  {path}")).fg(colors.muted);
                        lines.push(line);
                    }
                }
            }
            "source" => {
                if let Some(text) = args.get("source").and_then(Value::as_str) {
                    program(lines, text, true, colors);
                }
            }
            "arguments" => {
                if args.get("command").is_none()
                    && args.get("commands").is_none()
                    && args.get("source").is_none()
                    && args
                        .as_object()
                        .is_some_and(|fields| fields.len() > 1 || entry.arguments.len() > 100)
                {
                    let detail = Line::from(format!("  {args:#}"));
                    lines.push(detail);
                }
            }
            "result" => output(lines, entry, &args, colors),
            "gap" => {
                let gap = Line::default();
                lines.push(gap);
            }
            _ => {
                let notice = Line::from(format!("Unknown section: {section}"));
                lines.push(notice);
            }
        }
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
    let title = match history.mode {
        Mode::Chat => return,
        Mode::Compact => " Tools \u{b7} compact ",
        Mode::Full => " Tools \u{b7} full ",
    };
    let name = mode(history);
    let layout = crate::extensions::text(renderer, &[name]);
    let mut lines = Vec::new();
    let width = usize::from(frame.area().width).saturating_sub(6);
    for entry in history.entries.iter().rev() {
        if layout == "tool-card" && !entry.arguments.is_empty() {
            let result = custom_card(entry, history, renderer, colors, width);
            match result {
                Ok(rows) => lines.extend(rows),
                Err(error) => {
                    let message = error.to_string();
                    let line = Line::from(message);
                    lines.push(line);
                }
            }
        } else {
            card(&mut lines, entry, history, colors, &layout);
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
    let canvas = frame.area();
    frame.render_widget(Clear, canvas);
    frame.render_widget(visible, area);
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
