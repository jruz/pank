use crate::capabilities::{
    popup::{self, safe},
    render,
};
use crate::{command_output, completion::bindings, jobs, log_view, theme, tool_policy};
use crossterm::event::{Event, KeyCode, KeyEventKind};
use pank_gleam::contracts::editor::Bindings;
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
    empty: String,
    entries: Vec<Entry>,
    modal: pank_gleam::contracts::Modal,
}

pub struct Viewer {
    confirming: bool,
    file: PathBuf,
    index: usize,
    log: Option<log_view::Viewer>,
    message: String,
    panel: Panel,
    popup: popup::State,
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
    let panel = panel(&registry, &file).await?;
    Ok(Viewer {
        popup: popup::State::default(),
        registry,
        file,
        panel,
        index: 0,
        confirming: false,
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

pub fn position(view: &Viewer) -> (&'static str, popup::State, Option<usize>) {
    if let Some(log) = &view.log {
        let (state, cursor) = log_view::position(log);
        return ("log", state, cursor);
    }
    let cursor = (view.index < view.panel.entries.len()).then_some(view.index);
    ("jobs", view.popup, cursor)
}

pub fn navigate(view: &mut Viewer, binding: crate::editor::Binding) -> bool {
    if let Some(log) = &mut view.log {
        return log_view::navigate(log, binding);
    }
    let count = view.panel.entries.len();
    if view.confirming || !popup::navigate(&mut view.popup, &mut view.index, count, binding) {
        return false;
    }
    view.message.clear();
    true
}

pub fn back(view: &mut Viewer) -> bool {
    !std::mem::take(&mut view.confirming) && view.log.take().is_none()
}

pub async fn handle(view: &mut Viewer, event: Event, keys: &Bindings) -> bool {
    if let Some(log) = &mut view.log {
        if log_view::handle(log, event, keys).await {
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
    if !view.confirming
        && let Some(binding) = bindings::navigation(key, &name, keys)
        && navigate(view, binding)
    {
        return false;
    }
    match apply(view, name).await {
        Ok(close) => close,
        Err(error) => {
            view.message = error;
            false
        }
    }
}

fn footer(view: &Viewer, colors: &theme::Palette, width: usize) -> Vec<Line<'static>> {
    let mut rows = Vec::new();
    let controls = if view.confirming
        && let Some(entry) = selected(view)
    {
        let question = safe(&entry.confirm);
        let line = Line::from(question).fg(colors.warning).bold().centered();
        rows.push(line);
        &view.panel.confirmation
    } else {
        if !view.message.is_empty() {
            let message = safe(&view.message);
            let line = Line::from(message).centered();
            rows.push(line);
        }
        &view.panel.modal.controls
    };
    let shortcuts = popup::shortcuts(controls, colors, width);
    rows.extend(shortcuts);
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
        let fill = " ".repeat(space - line.width());
        line.push_span(fill);
        line.push_span(status);
        line.push_span(" ");
    } else {
        line = render::fit_line(line, width, "\u{2026}");
    }
    line
}

pub fn render(
    frame: &mut Frame<'_>,
    view: &Viewer,
    colors: &theme::Palette,
) -> ratatui::layout::Rect {
    if let Some(log) = &view.log {
        return log_view::render(frame, log, colors);
    }
    let limit = popup::size(view.popup, popup::Size::Standard);
    let width = popup::width(frame.area().width, limit);
    let count = view.panel.entries.len();
    let dialog = popup::Dialog {
        tabs: popup::tabs(&view.panel.modal, colors),
        title: popup::heading(&view.panel.modal.title, colors),
        limit,
        footer: footer(view, colors, width),
    };
    if count == 0 {
        let empty = safe(&view.panel.empty);
        let line = Line::from(empty).fg(colors.muted).centered();
        let lines = std::iter::once(line);
        return render::list(frame, dialog, colors, 1, None, lines);
    }
    let lines = view
        .panel
        .entries
        .iter()
        .enumerate()
        .map(|(index, entry)| job_row(entry, index == view.index, colors, width));
    let cursor = Some(view.index);
    render::list(frame, dialog, colors, count, cursor, lines)
}
