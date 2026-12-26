use crate::{
    capabilities::render::{self, Panel, Row, Start},
    context::Turn,
    editor::Binding,
    extensions::{self, Renderer},
    operation, picker,
    sessions::Entry,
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
    Session(usize),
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

pub enum Choices {
    Sessions(picker::Picker),
    Turns(turns::Manager),
}

pub struct Selector {
    pub choices: Choices,
    pub scroll: Scroll,
}

#[derive(Default)]
pub struct History {
    pub expanded: bool,
    pub help: Option<Scroll>,
    pub log: tool_log::History,
    pub mode: Mode,
    pub scroll: Scroll,
    pub selector: Option<Selector>,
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
    pub sessions: &'views mut Renderer,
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
    history.help = None;
    history.mode = mode;
    history.scroll = Scroll::default();
    history.selector = None;
}

pub fn placement(history: &History) -> Scroll {
    match (history.help, &history.selector) {
        (Some(scroll), _) => scroll,
        (None, Some(selector)) => selector.scroll,
        (None, None) => history.scroll,
    }
}

fn active(history: &mut History) -> &mut Scroll {
    match (&mut history.help, &mut history.selector) {
        (Some(scroll), _) => scroll,
        (None, Some(selector)) => &mut selector.scroll,
        (None, None) => &mut history.scroll,
    }
}

fn choices(history: &mut History) -> Option<&mut Choices> {
    if history.help.is_some() {
        return None;
    }
    history
        .selector
        .as_mut()
        .map(|selector| &mut selector.choices)
}

fn manager(history: &mut History) -> Option<&mut turns::Manager> {
    match &mut history.selector.as_mut()?.choices {
        Choices::Turns(manager) => Some(manager),
        Choices::Sessions(_) => None,
    }
}

fn sessions(history: &mut History) -> Option<&mut picker::Picker> {
    match choices(history)? {
        Choices::Sessions(picker) => Some(picker),
        Choices::Turns(_) => None,
    }
}

fn select_first(choices: &mut Choices) {
    match choices {
        Choices::Sessions(picker) => picker::first(picker),
        Choices::Turns(manager) => turns::first(manager),
    }
}

fn select_last(choices: &mut Choices) {
    match choices {
        Choices::Sessions(picker) => picker::end(picker),
        Choices::Turns(manager) => turns::end(manager),
    }
}

fn select_near(choices: &mut Choices, up: usize, down: usize) {
    match choices {
        Choices::Sessions(picker) => picker::shift(picker, up, down),
        Choices::Turns(manager) => turns::shift(manager, up, down),
    }
}

fn shift(history: &mut History, up: usize, down: usize) {
    if let Some(choices) = choices(history) {
        select_near(choices, up, down);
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

fn choose(history: &mut History, choices: Choices) {
    show(history, Mode::Chat);
    history.selector = Some(Selector {
        choices,
        scroll: Scroll::default(),
    });
}

pub fn manage(history: &mut History, rows: Vec<Turn>) {
    let manager = turns::manager(rows);
    let turns = Choices::Turns(manager);
    choose(history, turns);
}

pub fn browse(history: &mut History, command: String) {
    let picker = picker::picker(command);
    let sessions = Choices::Sessions(picker);
    choose(history, sessions);
}

pub fn fill(history: &mut History, listing: Result<Vec<Entry>, String>) {
    if let Some(picker) = sessions(history) {
        picker::fill(picker, listing);
    }
}

pub fn paste(history: &mut History, text: &str) -> bool {
    let Some(picker) = sessions(history) else {
        return false;
    };
    picker::paste(picker, text);
    true
}

pub fn pick(history: &mut History, binding: Binding, key: &str) -> picker::Reaction {
    let Some(picker) = sessions(history) else {
        return picker::Reaction::Ignored;
    };
    let reaction = picker::handle(picker, binding, key);
    if matches!(reaction, picker::Reaction::Chosen(_)) {
        show(history, Mode::Chat);
    }
    reaction
}

pub fn refresh(history: &mut History, rows: Vec<Turn>) {
    if let Some(manager) = manager(history) {
        turns::refresh(manager, rows);
    }
}

pub fn warn(history: &mut History, notice: String) {
    if let Some(manager) = manager(history) {
        turns::warn(manager, notice);
    }
}

pub fn managing(history: &History) -> bool {
    mode(history) == "context"
}

pub fn selections(history: &History) -> turns::Selections {
    match history.selector.as_ref().map(|selector| &selector.choices) {
        Some(Choices::Turns(manager)) => turns::selections(manager).clone(),
        Some(Choices::Sessions(_)) | None => turns::Selections::new(),
    }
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
    if let Some(selector) = &history.selector {
        return match selector.choices {
            Choices::Sessions(_) => "sessions",
            Choices::Turns(_) => "context",
        };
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
        Binding::Top => match choices(history) {
            Some(choices) => select_first(choices),
            None => leap(history, Place::Top),
        },
        Binding::Bottom => match choices(history) {
            Some(choices) => select_last(choices),
            None => leap(history, Place::Bottom),
        },
        Binding::ToggleTurn => {
            if let Some(Choices::Turns(manager)) = choices(history) {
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

fn choice_card(
    history: &History,
    index: usize,
    (renderer, colors): (&mut Renderer, &Palette),
    width: usize,
) -> io::Result<Vec<Line<'static>>> {
    let Some(selector) = &history.selector else {
        let none = Vec::new();
        return Ok(none);
    };
    match &selector.choices {
        Choices::Sessions(picker) => {
            let row = picker::row(picker, index, width);
            let session = serde_json::to_value(row)?;
            extensions::session_card(renderer, &session, colors, width)
        }
        Choices::Turns(manager) => {
            let row = turns::row(manager, index, width);
            let turn = serde_json::to_value(row)?;
            extensions::context_card(renderer, &turn, colors, width)
        }
    }
}

fn card(
    history: &History,
    item: Item,
    drawing: (&mut Renderer, &Palette),
    width: usize,
) -> io::Result<Vec<Line<'static>>> {
    let (log, expanded, index) = match item {
        Item::Help => return extensions::help_card(drawing.0, drawing.1, width),
        Item::Session(index) | Item::Turn(index) => {
            return choice_card(history, index, drawing, width);
        }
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
    if let Some(selector) = &history.selector {
        let rows = match &selector.choices {
            Choices::Sessions(picker) => (0..picker::count(picker)).map(Item::Session).collect(),
            Choices::Turns(manager) => (0..turns::count(manager)).map(Item::Turn).collect(),
        };
        return Some(rows);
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
                (None, Item::Call(_) | Item::Help | Item::Session(_) | Item::Turn(_)) => top,
            }
        }
    };
    Start::Row(row)
}

fn cursor(choices: &Choices) -> usize {
    match choices {
        Choices::Sessions(picker) => picker::cursor(picker),
        Choices::Turns(manager) => turns::cursor(manager),
    }
}

fn opening(history: &History, items: &[Item], place: Place) -> Start {
    let start = locate(items, place);
    match (&history.selector, start) {
        (Some(selector), Start::Row(top)) if history.help.is_none() => Start::Reveal {
            item: cursor(&selector.choices),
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

fn view<'views>(
    history: &History,
    renderers: Renderers<'views>,
) -> (&'views mut Renderer, &'views mut Renderer, Vec<String>) {
    let interface = renderers.interface;
    if history.help.is_some() {
        return (renderers.help, interface, Vec::new());
    }
    match history.selector.as_ref().map(|selector| &selector.choices) {
        Some(Choices::Sessions(picker)) => (renderers.sessions, interface, picker::summary(picker)),
        Some(Choices::Turns(manager)) => (renderers.context, interface, turns::summary(manager)),
        None => {
            let name = mode(history).to_owned();
            (renderers.tools, interface, vec![name])
        }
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
    let (renderer, interface, summary) = view(history, renderers);
    let args = summary.iter().map(String::as_str).collect::<Vec<_>>();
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
    let Some(items) = items(history, interface) else {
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
    history.help.is_some() || history.selector.is_some() || history.mode != Mode::Chat
}
