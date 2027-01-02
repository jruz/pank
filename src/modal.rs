use crate::capabilities::popup;
use crate::{
    capabilities::render::{self, Panel, Row, Start},
    context::Outline,
    editor::{Binding, Wheel},
    live, picker,
    sessions::Entry,
    theme::Palette,
    tool_log, turns,
};
use pank_gleam::contracts::commands::HelpView;
use ratatui::{
    Frame,
    text::{Line, Span},
};

use pank_gleam::contracts::context as policy;
use pank_gleam::contracts::{chat, scenario::Preview};
use std::{io, num::NonZeroU32, sync::Arc};
use unicode_width::UnicodeWidthStr as _;

pub type ToolsView = live::View<chat::ToolsSnapshot, Option<chat::ToolsOutput>>;
pub type View = live::View<policy::Overlay, policy::Panel>;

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
    pub body: ratatui::layout::Rect,
    pub down: usize,
    pub outer: Option<ratatui::layout::Rect>,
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
    pub popup: popup::State,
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
    pub context: &'views View,
    pub help: Option<Arc<HelpView>>,
    pub tools: &'views ToolsView,
    pub worker_limit: usize,
}

fn show(history: &mut History, mode: Mode) {
    if mode == Mode::Chat || history.mode == Mode::Chat {
        history.popup = popup::State::default();
    }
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

pub fn manage(history: &mut History, rows: Outline) {
    let manager = turns::manager(rows);
    let turns = Choices::Turns(manager);
    choose(history, turns);
}

pub fn browse(history: &mut History, intent: picker::Intent, command: String) {
    let picker = picker::picker(intent, command);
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

pub fn refresh(history: &mut History, rows: Outline) {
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

pub fn input_mode(history: &History) -> &'static str {
    match mode(history) {
        "sessions" if popup::list(history.popup) => "sessions-list",
        current => current,
    }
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
        Binding::ToggleFocus | Binding::ToggleScreen => {
            return popup::change(&mut history.popup, binding);
        }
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
        | Binding::ArmTop
        | Binding::EditPrompt
        | Binding::PreviousMessage
        | Binding::NextMessage
        | Binding::HalfPageUp
        | Binding::HalfPageDown
        | Binding::Ignore
        | Binding::Insert
        | Binding::Left
        | Binding::MessagesDown
        | Binding::MessagesUp
        | Binding::Newline
        | Binding::Right
        | Binding::Queue
        | Binding::Steer
        | Binding::ToggleMouse
        | Binding::Submit
        | Binding::WordLeft
        | Binding::WordRight
        | Binding::Yank => return false,
    }
    true
}

fn entry_item(history: &tool_log::History, index: usize) -> Option<chat::ToolCardItem> {
    match tool_log::card(history, index)? {
        tool_log::Card::Notice(label) => {
            let label = label.to_owned();
            let item = chat::ToolCardItem::Notice(label);
            Some(item)
        }
        tool_log::Card::Tool(call) => {
            let label = tool_log::label_text(&call).to_owned();
            let detail = tool_log::call_detail(&call);
            let detail = Box::new(detail);
            let status = tool_log::call_status(&call);
            Some(chat::ToolCardItem::Call {
                label,
                detail,
                status,
            })
        }
    }
}

fn worker_item(worker: &tool_log::Snapshot) -> chat::ToolCardItem {
    let card = chat::WorkerCard {
        id: worker.id.clone(),
        session: worker.session.clone(),
        cwd: worker.cwd.clone(),
        role: worker.role.clone(),
        model: worker.model.clone(),
        state: worker.state,
        message: worker.message.clone(),
        output: worker.output.clone(),
        tokens: worker.tokens,
        budget: worker.window,
        settlement: worker.settlement.clone(),
    };
    let boxed = Box::new(card);
    chat::ToolCardItem::Worker(boxed)
}

fn call_window(history: &History, height: u16) -> std::ops::Range<usize> {
    let total = tool_log::recent(&history.log).len();
    let page = usize::from(height).max(10);
    let anchor = match history.scroll.place {
        Place::Bottom => total,
        Place::At(Item::Call(index), _) => total.saturating_sub(index + 1),
        Place::Top | Place::At(_, _) => 0,
    };
    let chunk = anchor.div_euclid(page) * page;
    let first = chunk.saturating_sub(page);
    let last = total.min(chunk + 2 * page);
    total - last..total - first
}

#[must_use]
pub fn tools_snapshot(
    history: &History,
    width: usize,
    height: u16,
    worker_limit: usize,
) -> chat::ToolsSnapshot {
    if history.help.is_some() || history.selector.is_some() || history.mode == Mode::Chat {
        return chat::ToolsSnapshot {
            window: Some(0..0),
            mode: chat::ToolMode::Main,
            expanded: false,
            width,
            items: Vec::new(),
        };
    }
    if history.mode != Mode::Full {
        let window = call_window(history, height);
        let items = window
            .clone()
            .rev()
            .filter_map(|index| entry_item(&history.log, index))
            .collect();
        return chat::ToolsSnapshot {
            mode: chat::ToolMode::Main,
            window: Some(window),
            expanded: history.expanded,
            width,
            items,
        };
    }
    let mut items = Vec::new();
    for worker in &history.workers {
        let header = worker_item(worker);
        items.push(header);
        for index in tool_log::recent(&worker.tools).take(worker_limit) {
            if let Some(item) = entry_item(&worker.tools, index) {
                items.push(item);
            }
        }
    }
    chat::ToolsSnapshot {
        window: None,
        mode: chat::ToolMode::Subagents,
        expanded: history.worker_expanded,
        width,
        items,
    }
}

pub fn update(
    view: &View,
    history: &History,
    input: Option<u32>,
    window: NonZeroU32,
    columns: u16,
) -> io::Result<()> {
    if let Some(selector) = &history.selector {
        let limit = popup::size(history.popup, popup::Size::Wide);
        let width = popup::width(columns, limit);
        let data = match &selector.choices {
            Choices::Sessions(picker) => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(io::Error::other)?
                    .as_secs();
                picker::overlay(picker, width, now)
            }
            Choices::Turns(manager) => turns::overlay(manager, width, input, window),
        };
        let private = searching(history);
        live::update_sensitive(view, data, private);
    }
    Ok(())
}

fn choice_card(
    panel: &policy::Panel,
    index: usize,
    colors: &Palette,
) -> io::Result<Vec<Line<'static>>> {
    let Some(row) = panel.rows.get(index) else {
        let empty = Vec::new();
        return Ok(empty);
    };
    let spans = row
        .iter()
        .map(|span| {
            let roles = render::roles(&span.style).map_err(io::Error::other)?;
            let style = render::combined(&roles, colors);
            let text = span.text.clone();
            let segment = ratatui::text::Span::styled(text, style);
            Ok(segment)
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok(vec![Line::from(spans)])
}

fn items(history: &History, limit: usize) -> Vec<Item> {
    if history.help.is_some() {
        return vec![Item::Help];
    }
    if let Some(selector) = &history.selector {
        let rows = match &selector.choices {
            Choices::Sessions(picker) => (0..picker::count(picker)).map(Item::Session).collect(),
            Choices::Turns(manager) => (0..turns::count(manager)).map(Item::Turn).collect(),
        };
        return rows;
    }
    history
        .workers
        .iter()
        .enumerate()
        .flat_map(|(position, worker)| {
            let calls = tool_log::recent(&worker.tools).take(limit).map(Some);
            std::iter::once(None)
                .chain(calls)
                .map(move |call| Item::Worker(position, call))
        })
        .collect()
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

fn anchored(items: &[Item], (row, popup): (Row, render::Popup)) -> Scroll {
    let place = match items.get(row.item) {
        Some(item) if (row.item, row.offset) != (0, 0) => Place::At(*item, row.offset),
        _ => Place::Top,
    };
    Scroll {
        body: popup.body,
        outer: Some(popup.outer),
        place,
        ..Scroll::default()
    }
}

fn help_lines(view: &HelpView, colors: &Palette) -> Vec<Line<'static>> {
    let bold = render::role("bold").map_or_default(|role| render::combined(&[role], colors));
    let accent = render::role("accent").map_or_default(|role| render::combined(&[role], colors));
    let width = std::num::NonZeroUsize::from(view.key_column).get();
    let mut lines = Vec::new();
    for section in &view.sections {
        let heading = section.title.clone();
        let title_span = Span::styled(heading, bold);
        let title_line = Line::from(title_span);
        lines.push(title_line);
        for shortcut in &section.shortcuts {
            let key_width = shortcut.key.width();
            let padding = width.saturating_sub(key_width);
            let spaces = " ".repeat(padding);
            let padded = format!("{}{}", shortcut.key, spaces);
            let description = shortcut.description.clone();
            let indent = Span::raw("  ");
            let key_span = Span::styled(padded, accent);
            let desc_span = Span::raw(description);
            let row = vec![indent, key_span, desc_span];
            let line = Line::from(row);
            lines.push(line);
        }
        let blank = Line::default();
        lines.push(blank);
    }
    lines
}

fn render_help(
    frame: &mut Frame<'_>,
    history: &History,
    colors: &Palette,
    view: &HelpView,
    scroll: Scroll,
) -> Scroll {
    let panel = Panel {
        state: history.popup,
        fill_height: false,
        searchable: false,
        modal: &view.modal,
        colors,
    };
    let items = &[Item::Help];
    let start = opening(history, items, scroll.place);
    let moves = (scroll.up, scroll.down);
    let lines = if view.sections.is_empty() {
        let label = view.empty.clone();
        vec![Line::from(label)]
    } else {
        help_lines(view, colors)
    };
    let row = render::overlay(frame, &panel, 1, (start, moves), |_| lines.clone());
    row.map_or(scroll, |position| anchored(items, position))
}

pub fn searching(history: &History) -> bool {
    history.selector.as_ref().is_some_and(
        |selector| matches!(&selector.choices, Choices::Sessions(list) if picker::searching(list)),
    )
}

fn context_panel(view: &View, history: &History) -> Option<policy::Panel> {
    let private = searching(history);
    let mut panel = live::dialog(view, private)?;
    if let Some(error) = live::error(view, crate::handoff::FILE) {
        let message = error
            .lines()
            .take(2)
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(" ");
        panel.modal.controls = vec![(String::new(), message)];
    }
    Some(panel)
}

fn render_tools(
    frame: &mut Frame<'_>,
    history: &History,
    colors: &Palette,
    output: &chat::ToolsOutput,
    items: &[Item],
    scroll: Scroll,
) -> Scroll {
    let limit = popup::size(history.popup, popup::Size::Wide);
    let width = popup::width(frame.area().width, limit);
    let panel = Panel {
        state: history.popup,
        fill_height: output.panel.fill_height,
        searchable: false,
        modal: &output.panel.modal,
        colors,
    };
    let start = opening(history, items, scroll.place);
    let moves = (scroll.up, scroll.down);
    let count = items.len().max(1);
    let row = render::overlay(frame, &panel, count, (start, moves), |index| {
        if items.is_empty() {
            return vec![Line::from(output.panel.empty.clone())];
        }
        let Some(node) = output.cards.get(index) else {
            return Vec::new();
        };
        match render::node(node, colors, width) {
            Ok(doc) => doc.lines,
            Err(error) => {
                let message = error.to_string();
                vec![Line::from(message)]
            }
        }
    });
    let Some(position) = row else { return scroll };
    let mut next = anchored(items, position);
    if matches!(next.place, Place::Top)
        && let Some(window) = &output.window
        && window.end < tool_log::recent(&history.log).len()
        && let Some(first) = items.first()
    {
        next.place = Place::At(*first, 0);
    }
    next
}

pub fn render(
    frame: &mut Frame<'_>,
    history: &History,
    colors: &Palette,
    renderers: &Renderers<'_>,
    sample: Option<&Preview>,
) -> Scroll {
    let isolated = History::default();
    let start = Scroll::default();
    match sample {
        Some(Preview::Tools(output)) => {
            let cards = (0..output.cards.len()).map(Item::Call).collect::<Vec<_>>();
            return render_tools(frame, &isolated, colors, output, &cards, start);
        }
        Some(Preview::Context(content)) => {
            let cards = (0..content.rows.len()).map(Item::Turn).collect::<Vec<_>>();
            return render_context(frame, &isolated, colors, content, &cards, start);
        }
        Some(Preview::Help(help)) => return render_help(frame, &isolated, colors, help, start),
        _ => {}
    }
    let scroll = Scroll {
        outer: None,
        ..placement(history)
    };
    if !open(history) {
        return scroll;
    }
    if history.help.is_some() {
        let Some(help) = renderers.help.as_deref() else {
            return scroll;
        };
        return render_help(frame, history, colors, help, scroll);
    }
    let limit = renderers.worker_limit;
    if history.selector.is_none() {
        let Some(output) = live::value(renderers.tools) else {
            return scroll;
        };
        let items = match &output.window {
            Some(window) => window.clone().rev().map(Item::Call).collect(),
            None => items(history, limit),
        };
        let next = render_tools(frame, history, colors, &output, &items, scroll);
        let expected =
            (history.mode == Mode::Compact).then(|| call_window(history, frame.area().height));
        return if output.window == expected {
            next
        } else {
            Scroll {
                outer: next.outer,
                ..scroll
            }
        };
    }
    let items = items(history, limit);
    let Some(content) = context_panel(renderers.context, history) else {
        return scroll;
    };
    render_context(frame, history, colors, &content, &items, scroll)
}
fn render_context(
    frame: &mut Frame<'_>,
    history: &History,
    colors: &Palette,
    content: &policy::Panel,
    items: &[Item],
    scroll: Scroll,
) -> Scroll {
    let panel = Panel {
        state: history.popup,
        fill_height: false,
        searchable: mode(history) == "sessions",
        modal: &content.modal,
        colors,
    };
    let start = opening(history, items, scroll.place);
    let moves = (scroll.up, scroll.down);
    let count = items.len().max(1);
    let row = render::overlay(frame, &panel, count, (start, moves), |index| {
        let Some(Item::Session(item) | Item::Turn(item)) = items.get(index) else {
            let label = content.empty.clone();
            return vec![Line::from(label)];
        };
        match choice_card(content, *item, colors) {
            Ok(rows) => rows,
            Err(error) => {
                let message = error.to_string();
                vec![Line::from(message)]
            }
        }
    });
    row.map_or(scroll, |position| anchored(items, position))
}

pub fn wheel(history: &mut History, direction: Wheel) {
    match direction {
        Wheel::Up(lines) => {
            let rows = std::num::NonZeroUsize::from(lines).get();
            shift(history, rows, 0);
        }
        Wheel::Down(lines) => {
            let rows = std::num::NonZeroUsize::from(lines).get();
            shift(history, 0, rows);
        }
    }
}

pub fn open(history: &History) -> bool {
    history.help.is_some() || history.selector.is_some() || history.mode != Mode::Chat
}
