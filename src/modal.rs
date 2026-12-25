use crate::{
    capabilities::render::{self, Panel, Row, Start},
    context::Turn,
    editor::Binding,
    extensions::{self, Renderer},
    operation,
    theme::Palette,
    tool_log, turns,
};
use ratatui::{Frame, text::Line};
use serde_json::Value;
use std::io;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Call(usize),
    Help,
    Turn(usize),
    Worker(usize, Option<usize>),
}

#[derive(Clone, Copy, Default)]
pub enum Place {
    At(Item, usize),
    Bottom,
    #[default]
    Top,
}

#[derive(Clone, Copy, Default)]
pub struct Scroll {
    pub down: usize,
    pub place: Place,
    pub up: usize,
}

#[derive(Default)]
pub struct Context {
    pub manager: turns::Manager,
    pub scroll: Scroll,
}

#[derive(Default)]
pub struct History {
    pub context: Option<Context>,
    pub expanded: bool,
    pub help: Option<Scroll>,
    pub log: tool_log::History,
    pub mode: Mode,
    pub scroll: Scroll,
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

pub struct Renderers<'views> {
    pub context: &'views mut Renderer,
    pub help: &'views mut Renderer,
    pub interface: &'views mut Renderer,
    pub tools: &'views mut Renderer,
}

#[derive(serde::Serialize)]
struct ToolEvent<'entry> {
    agent: Option<&'entry str>,
    arguments: Value,
    elapsed: Option<f32>,
    failed: bool,
    label: &'entry str,
    live: bool,
    mode: &'static str,
    operations: Value,
    raw: &'entry str,
    result: Option<&'entry str>,
    width: usize,
}

fn show(history: &mut History, mode: Mode) {
    history.context = None;
    history.help = None;
    history.mode = mode;
    history.scroll = Scroll::default();
}

pub fn placement(history: &History) -> Scroll {
    match (history.help, &history.context) {
        (Some(scroll), _) => scroll,
        (None, Some(context)) => context.scroll,
        (None, None) => history.scroll,
    }
}

fn active(history: &mut History) -> &mut Scroll {
    match (&mut history.help, &mut history.context) {
        (Some(scroll), _) => scroll,
        (None, Some(context)) => &mut context.scroll,
        (None, None) => &mut history.scroll,
    }
}

fn managed(history: &mut History) -> Option<&mut turns::Manager> {
    if history.help.is_some() {
        return None;
    }
    history.context.as_mut().map(|context| &mut context.manager)
}

fn shift(history: &mut History, up: usize, down: usize) {
    if let Some(manager) = managed(history) {
        turns::shift(manager, up, down);
        return;
    }
    let scroll = active(history);
    scroll.up += up;
    scroll.down += down;
}

fn leap(history: &mut History, place: Place) {
    *active(history) = Scroll {
        place,
        ..Scroll::default()
    };
}

pub fn manage(history: &mut History, rows: Vec<Turn>) {
    show(history, Mode::Chat);
    history.context = Some(Context {
        manager: turns::manager(rows),
        scroll: Scroll::default(),
    });
}

pub fn refresh(history: &mut History, rows: Vec<Turn>) {
    if let Some(context) = &mut history.context {
        turns::refresh(&mut context.manager, rows);
    }
}

pub fn warn(history: &mut History, notice: String) {
    if let Some(context) = &mut history.context {
        turns::warn(&mut context.manager, notice);
    }
}

pub fn managing(history: &History) -> bool {
    history.context.is_some()
}

pub fn selections(history: &History) -> turns::Selections {
    history
        .context
        .iter()
        .flat_map(|context| turns::selections(&context.manager).clone())
        .collect()
}

pub fn arrange(history: &mut History, scroll: Scroll) {
    *active(history) = scroll;
}

pub fn shows_workers(history: &History) -> bool {
    history.mode == Mode::Full
}

pub fn mode(history: &History) -> &'static str {
    if history.help.is_some() {
        return "help";
    }
    if history.context.is_some() {
        return "context";
    }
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
        Binding::Help => {
            let top = Scroll::default();
            history.help = Some(top);
        }
        Binding::Back => history.help = None,
        _ if !open(history) => return false,
        Binding::Up => shift(history, 1, 0),
        Binding::Down => shift(history, 0, 1),
        Binding::PageUp => shift(history, 10, 0),
        Binding::PageDown => shift(history, 0, 10),
        Binding::Top => match managed(history) {
            Some(manager) => turns::first(manager),
            None => leap(history, Place::Top),
        },
        Binding::Bottom => match managed(history) {
            Some(manager) => turns::end(manager),
            None => leap(history, Place::Bottom),
        },
        Binding::ToggleTurn => {
            if let Some(manager) = managed(history) {
                turns::toggle(manager);
            }
        }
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
        | Binding::MessagesDown
        | Binding::MessagesUp
        | Binding::Newline
        | Binding::Right
        | Binding::Steer
        | Binding::ToggleMouse
        | Binding::Submit
        | Binding::WordLeft
        | Binding::WordRight
        | Binding::Yank => return false,
    }
    true
}

fn tool_event(call: &tool_log::Call, expanded: bool, width: usize) -> io::Result<Value> {
    let entry = &*call.entry;
    let args = serde_json::from_str::<Value>(&entry.arguments)?;
    let elapsed = entry
        .elapsed
        .or_else(|| entry.started.map(|time| time.elapsed()))
        .map(|duration| duration.as_secs_f32());
    let tool = ToolEvent {
        agent: call.agent.as_deref(),
        arguments: args,
        elapsed,
        failed: entry.failed,
        label: &entry.label,
        live: entry.live,
        mode: detail(expanded),
        operations: operation::view(&call.operations)?,
        raw: &entry.arguments,
        result: entry.output.as_deref(),
        width,
    };
    let event = serde_json::to_value(tool)?;
    Ok(event)
}

pub fn last_call(
    call: Option<&tool_log::Call>,
    renderer: &mut Renderer,
    colors: &Palette,
    width: usize,
) -> io::Result<Vec<Line<'static>>> {
    let event = match call {
        Some(call) => tool_event(call, false, width)?,
        None => Value::Null,
    };
    extensions::activity(renderer, &event, colors, width)
}

fn detail(expanded: bool) -> &'static str {
    if expanded { "full" } else { "compact" }
}

fn worker_card(
    worker: &tool_log::Snapshot,
    expanded: bool,
    (renderer, colors): (&mut Renderer, &Palette),
    width: usize,
) -> io::Result<Vec<Line<'static>>> {
    let row = serde_json::json!({
        "label": "worker",
        "mode": detail(expanded),
        "arguments": worker.arguments,
        "settlement": worker.settlement,
        "result": worker.output,
    });
    extensions::tool_card(renderer, &row, colors, width)
}

fn entry_card(
    history: &tool_log::History,
    index: usize,
    expanded: bool,
    (renderer, colors): (&mut Renderer, &Palette),
    width: usize,
) -> io::Result<Vec<Line<'static>>> {
    let Some(entry) = history.entries.get(index) else {
        let none = Vec::new();
        return Ok(none);
    };
    if tool_log::is_notice(entry) {
        let label = entry.label.clone();
        let notice = Line::from(label);
        return Ok(vec![notice, Line::default()]);
    }
    let call = tool_log::Call {
        agent: None,
        entry: std::sync::Arc::clone(entry),
        operations: tool_log::operations(history, entry),
    };
    let event = tool_event(&call, expanded, width)?;
    extensions::tool_card(renderer, &event, colors, width)
}

fn turn_card(
    history: &History,
    index: usize,
    (renderer, colors): (&mut Renderer, &Palette),
    width: usize,
) -> io::Result<Vec<Line<'static>>> {
    let row = history
        .context
        .as_ref()
        .and_then(|context| turns::row(&context.manager, index, width));
    let turn = serde_json::to_value(row)?;
    extensions::context_card(renderer, &turn, colors, width)
}

fn card(
    history: &History,
    item: Item,
    drawing: (&mut Renderer, &Palette),
    width: usize,
) -> io::Result<Vec<Line<'static>>> {
    let (log, expanded, index) = match item {
        Item::Help => return extensions::help_card(drawing.0, drawing.1, width),
        Item::Turn(index) => return turn_card(history, index, drawing, width),
        Item::Call(index) => (&history.log, history.expanded, index),
        Item::Worker(position, call) => {
            let Some(worker) = history.workers.get(position) else {
                let none = Vec::new();
                return Ok(none);
            };
            let expanded = history.worker_expanded;
            let Some(index) = call else {
                return worker_card(worker, expanded, drawing, width);
            };
            (&*worker.tools, expanded, index)
        }
    };
    entry_card(log, index, expanded, drawing, width)
}

fn recent(history: &tool_log::History) -> impl Iterator<Item = usize> {
    (0..history.entries.len()).rev()
}

fn items(history: &History, interface: &mut Renderer) -> Option<Vec<Item>> {
    if history.help.is_some() {
        return Some(vec![Item::Help]);
    }
    if let Some(context) = &history.context {
        let rows = 0..turns::count(&context.manager);
        let turns = rows.map(Item::Turn).collect();
        return Some(turns);
    }
    if history.mode != Mode::Full {
        let calls = recent(&history.log).map(Item::Call).collect();
        return Some(calls);
    }
    let setting = extensions::text(interface, &["worker-tool-limit"]);
    let limit = match setting.parse::<usize>() {
        Ok(limit) => limit,
        Err(error) => {
            tracing::error!(%error);
            return None;
        }
    };
    let rows = history
        .workers
        .iter()
        .enumerate()
        .flat_map(|(position, worker)| {
            let calls = recent(&worker.tools).take(limit).map(Some);
            std::iter::once(None)
                .chain(calls)
                .map(move |call| Item::Worker(position, call))
        })
        .collect();
    Some(rows)
}

fn locate(items: &[Item], place: Place) -> Start {
    let top = Row { item: 0, offset: 0 };
    let row = match place {
        Place::Bottom => return Start::Bottom,
        Place::Top => top,
        Place::At(anchor, offset) => {
            let found = items.iter().position(|item| *item == anchor);
            match (found, anchor) {
                (Some(item), _) => Row { item, offset },
                (None, Item::Worker(position, _)) => {
                    let header = Item::Worker(position, None);
                    let nearest = items.iter().position(|item| *item == header);
                    nearest.map_or(top, |item| Row { item, offset: 0 })
                }
                (None, Item::Call(_) | Item::Help | Item::Turn(_)) => top,
            }
        }
    };
    Start::Row(row)
}

fn opening(history: &History, items: &[Item], place: Place) -> Start {
    let start = locate(items, place);
    match (&history.context, start) {
        (Some(context), Start::Row(top)) if history.help.is_none() => Start::Reveal {
            item: turns::cursor(&context.manager),
            top,
        },
        _ => start,
    }
}

fn anchored(items: &[Item], row: Row) -> Scroll {
    let place = match items.get(row.item) {
        Some(item) if (row.item, row.offset) != (0, 0) => Place::At(*item, row.offset),
        _ => Place::Top,
    };
    Scroll {
        place,
        ..Scroll::default()
    }
}

pub fn render(
    frame: &mut Frame<'_>,
    history: &History,
    colors: &Palette,
    renderers: Renderers<'_>,
) -> Scroll {
    let scroll = placement(history);
    if !open(history) {
        return scroll;
    }
    let summary = history
        .context
        .as_ref()
        .map(|context| turns::summary(&context.manager));
    let (renderer, args) = match &summary {
        _ if history.help.is_some() => (renderers.help, Vec::new()),
        Some(turns::Summary {
            active,
            notice,
            total,
        }) => (
            renderers.context,
            vec![active.as_str(), total.as_str(), notice.as_str()],
        ),
        None => (renderers.tools, vec![mode(history)]),
    };
    let layout = extensions::text(renderer, &args);
    let fields = layout.lines().collect::<Vec<_>>();
    let [title, help, empty, spacing] = fields.as_slice() else {
        return scroll;
    };
    let panel = Panel {
        help,
        spacing,
        title,
    };
    let Some(items) = items(history, renderers.interface) else {
        return scroll;
    };
    let width = usize::from(frame.area().width).saturating_sub(6);
    let start = opening(history, &items, scroll.place);
    let moves = (scroll.up, scroll.down);
    let count = items.len().max(1);
    let row = render::overlay(frame, &panel, count, (start, moves), |index| {
        let Some(item) = items.get(index) else {
            let label = (*empty).to_owned();
            return vec![Line::from(label)];
        };
        match card(history, *item, (&mut *renderer, colors), width) {
            Ok(rows) => rows,
            Err(error) => {
                let message = error.to_string();
                vec![Line::from(message)]
            }
        }
    });
    row.map_or(scroll, |position| anchored(&items, position))
}

pub fn wheel(history: &mut History, kind: crossterm::event::MouseEventKind) {
    use crossterm::event::MouseEventKind;
    match kind {
        MouseEventKind::ScrollUp => shift(history, 3, 0),
        MouseEventKind::ScrollDown => shift(history, 0, 3),
        MouseEventKind::Down(_)
        | MouseEventKind::Up(_)
        | MouseEventKind::Drag(_)
        | MouseEventKind::Moved
        | MouseEventKind::ScrollLeft
        | MouseEventKind::ScrollRight => {}
    }
}

pub fn open(history: &History) -> bool {
    history.help.is_some() || history.context.is_some() || history.mode != Mode::Chat
}
