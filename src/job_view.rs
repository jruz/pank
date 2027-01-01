use crate::capabilities::render;
use crate::{command_output, jobs, log_view, theme, tool_policy};
use crossterm::event::{Event, KeyCode, KeyEventKind};
use pank_gleam::contracts::tools::Event as Policy;
use ratatui::{
    Frame,
    style::Stylize as _,
    text::{Line, Span},
};
use std::path::PathBuf;

#[derive(serde::Deserialize)]
struct Entry {
    active: bool,
    command: String,
    compact: String,
    confirm: String,
    finished: String,
    label: String,
    path: String,
    status: String,
    stopping: String,
}

#[derive(serde::Deserialize)]
struct Panel {
    confirmation: Vec<(String, String)>,
    controls: Vec<(String, String)>,
    empty: String,
    entries: Vec<Entry>,
}

pub struct Viewer {
    confirming: bool,
    file: PathBuf,
    heading: String,
    index: usize,
    log: Option<log_view::Viewer>,
    message: String,
    panel: Panel,
    registry: jobs::Registry,
}

async fn panel(registry: &jobs::Registry, file: &std::path::Path) -> Result<Panel, String> {
    let rows = jobs::listing(registry, true).await;
    let source = Some(file);
    let event = Policy::JobPanel(rows);
    tool_policy::request(source, event)
        .await
        .map_err(|error| error.to_string())
}

pub async fn open(registry: jobs::Registry, file: PathBuf) -> Result<Viewer, String> {
    let path = file.as_path();
    let source = Some(path);
    let heading = jobs::dispatch(&registry, source, "jobs", "").await;

    let panel = panel(&registry, &file).await?;
    Ok(Viewer {
        registry,
        file,
        panel,
        index: 0,
        confirming: false,
        heading,
        message: String::new(),
        log: None,
    })
}

fn selected(view: &Viewer) -> Option<&Entry> {
    view.panel.entries.get(view.index)
}

pub async fn refresh(view: &mut Viewer) {
    if let Some(log) = &mut view.log {
        return log_view::refresh(log).await;
    }
    let next = match panel(&view.registry, &view.file).await {
        Ok(data) => data,
        Err(error) => {
            view.message = error;
            view.confirming = false;
            return;
        }
    };
    let index = selected(view)
        .and_then(|current| next.entries.iter().position(|row| row.path == current.path));
    if let Some(position) = index {
        view.index = position;
    } else {
        let last = next.entries.len().saturating_sub(1);
        view.index = view.index.min(last);
        view.confirming = false;
        view.message.clear();
    }
    view.panel = next;
}

async fn stop(view: &Viewer, entry: &Entry) -> Result<String, String> {
    let (id, _) = command_output::reference(&entry.path).map_err(|error| error.to_string())?;
    let message = if jobs::stop_running(&view.registry, id).await {
        entry.stopping.clone()
    } else {
        entry.finished.clone()
    };
    Ok(message)
}

async fn apply(view: &mut Viewer, name: String) -> Result<bool, String> {
    let event = Policy::JobKey(name);
    let path = view.file.as_path();
    let file = Some(path);
    let action: String = tool_policy::request(file, event)
        .await
        .map_err(|error| error.to_string())?;
    view.message.clear();
    if std::mem::take(&mut view.confirming) {
        if action == "confirm"
            && let Some(entry) = selected(view)
        {
            view.message = stop(view, entry).await?;
        }
        return Ok(false);
    }
    match (action.as_str(), view.panel.entries.get(view.index)) {
        ("close", _) => return Ok(true),
        ("up", _) => view.index = view.index.saturating_sub(1),
        ("down", _) if view.index + 1 < view.panel.entries.len() => view.index += 1,
        ("open", Some(entry)) => {
            let registry = std::sync::Arc::clone(&view.registry);
            let source = view.file.clone();
            let log = log_view::open(registry, source, &entry.path).await?;
            view.log = Some(log);
        }
        ("stop", Some(entry)) if entry.active => view.confirming = true,
        ("stop", Some(entry)) => entry.finished.clone_into(&mut view.message),
        _ => {}
    }
    Ok(false)
}

pub async fn handle(view: &mut Viewer, event: Event) -> bool {
    if let Some(log) = &mut view.log {
        if log_view::handle(log, event).await {
            view.log = None;
            refresh(view).await;
        }
        return false;
    }
    let Event::Key(key) = event else { return false };
    if key.kind == KeyEventKind::Release {
        return false;
    }
    let name = if let KeyCode::Char(ch) = key.code {
        ch.to_string()
    } else {
        format!("{:?}", key.code)
    };
    match apply(view, name).await {
        Ok(close) => close,
        Err(error) => {
            view.message = error;
            false
        }
    }
}

fn safe(text: &str) -> Span<'static> {
    Span::raw(
        text.chars()
            .filter(|ch| !ch.is_control())
            .collect::<String>(),
    )
}

fn footer(view: &Viewer, colors: &theme::Palette, width: usize) -> Vec<Line<'static>> {
    let mut rows = Vec::new();
    let controls = if view.confirming
        && let Some(entry) = selected(view)
    {
        rows.push(
            Line::from(safe(&entry.confirm))
                .fg(colors.warning)
                .bold()
                .centered(),
        );
        &view.panel.confirmation
    } else {
        if !view.message.is_empty() {
            rows.push(Line::from(safe(&view.message)).centered());
        }
        &view.panel.controls
    };
    let mut line = Line::default();
    for (key, action) in controls {
        let key = safe(key).fg(colors.accent).bold();
        let label = safe(action).fg(colors.text);
        if line.width() > 0 {
            if line.width() + key.width() + label.width() + 5 > width {
                rows.push(line.centered());
                line = Line::default();
            } else {
                line.push_span("    ");
            }
        }
        line.push_span(key);
        line.push_span(" ");
        line.push_span(label);
    }
    rows.push(line.centered());
    rows
}

fn job_row(entry: &Entry, focused: bool, colors: &theme::Palette, width: usize) -> Line<'static> {
    let mut status = safe(&entry.status).fg(colors.muted);
    if width < status.width() + 19 {
        status = safe(&entry.compact).fg(colors.muted);
    }
    let marker = if focused { " \u{203a} " } else { "   " };
    let mut line = Line::from(vec![
        marker.fg(colors.accent).bold(),
        safe(&entry.label).fg(colors.muted),
        Span::raw("  "),
        safe(&entry.command).fg(colors.text),
    ]);
    if width >= status.width() + 14 {
        let space = width - status.width() - 1;
        line = render::fit_line(line, space - 2, "\u{2026}");
        line.push_span(" ".repeat(space - line.width()));
        line.push_span(status);
        line.push_span(" ");
    } else {
        line = render::fit_line(line, width, "\u{2026}");
        line.push_span(" ".repeat(width.saturating_sub(line.width())));
    }
    if focused { line.bg(colors.panel) } else { line }
}

pub fn render(frame: &mut Frame<'_>, view: &Viewer, colors: &theme::Palette) {
    if let Some(log) = &view.log {
        return log_view::render(frame, log, colors);
    }
    let title = Line::from(vec![Span::raw(" "), safe(&view.heading), Span::raw(" ")])
        .fg(colors.accent)
        .bold();
    let width = usize::from(render::popup_width(frame, 76));
    let hints = footer(view, colors, width);
    let count = view.panel.entries.len();
    let height = (count + hints.len() + 3).max(9);
    let area = render::popup(frame, 76, height, title);
    let room = usize::from(area.height).saturating_sub(hints.len());
    let padding = room.saturating_sub(1).min(3);
    let available = room - padding;
    let first = view
        .index
        .saturating_sub(available.midpoint(0))
        .min(count.saturating_sub(available));
    let mut rows = Vec::new();
    if padding >= 2 {
        rows.push(Line::default());
    }
    if count == 0 {
        rows.push(
            Line::from(safe(&view.panel.empty))
                .fg(colors.muted)
                .centered(),
        );
    }
    for (index, entry) in view
        .panel
        .entries
        .iter()
        .enumerate()
        .skip(first)
        .take(available)
    {
        rows.push(job_row(entry, index == view.index, colors, width));
    }
    let footer_start = room.saturating_sub(usize::from(padding == 3));
    rows.resize_with(footer_start, Line::default);
    rows.extend(hints);
    render::rows(frame, area, rows);
}
