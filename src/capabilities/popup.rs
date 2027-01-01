use crate::theme::Palette;
use pank_gleam::contracts::editor::Binding;
use ratatui::text::{Line, Span};

#[derive(Clone, Copy)]
pub enum Size {
    Screen,
    Standard,
    Wide,
}

pub struct Dialog {
    pub footer: Vec<Line<'static>>,
    pub limit: Size,
    pub tabs: Line<'static>,
    pub title: Line<'static>,
}

#[derive(Clone, Copy, Default)]
pub struct State {
    fullscreen: bool,
    list: bool,
}

pub fn size(state: State, normal: Size) -> Size {
    if state.fullscreen {
        Size::Screen
    } else {
        normal
    }
}

pub fn list(state: State) -> bool {
    state.list
}

pub fn change(state: &mut State, binding: Binding) -> bool {
    if binding == Binding::ToggleFocus {
        state.list = !state.list;
    } else if binding == Binding::ToggleScreen {
        state.fullscreen = !state.fullscreen;
    } else {
        return false;
    }
    true
}

pub fn navigate(state: &mut State, cursor: &mut usize, count: usize, binding: Binding) -> bool {
    let last = count.saturating_sub(1);
    *cursor = if binding == Binding::Up {
        cursor.saturating_sub(1)
    } else if binding == Binding::Down {
        (*cursor + 1).min(last)
    } else if binding == Binding::PageUp {
        cursor.saturating_sub(10)
    } else if binding == Binding::PageDown {
        (*cursor + 10).min(last)
    } else if binding == Binding::Top {
        0
    } else if binding == Binding::Bottom {
        last
    } else {
        return change(state, binding);
    };
    true
}

pub fn maximum(rows: u16) -> u16 {
    let margin = rows.div_ceil(5);
    rows.saturating_sub(margin).max(11).min(rows)
}

pub fn width(columns: u16, limit: Size) -> usize {
    let inner = inner_width(columns, limit);
    usize::from(inner)
}

pub fn inner_width(columns: u16, limit: Size) -> u16 {
    outer_width(columns, limit).saturating_sub(4)
}

pub fn outer_width(columns: u16, limit: Size) -> u16 {
    let margin = columns.saturating_sub(4);
    match limit {
        Size::Screen => columns,
        Size::Standard => margin.min(76),
        Size::Wide => margin.min(104),
    }
}

pub fn safe(text: &str) -> Span<'static> {
    let content = text
        .chars()
        .filter(|ch| !ch.is_control())
        .collect::<String>();
    Span::raw(content)
}

pub fn heading(title: &str, colors: &Palette) -> Line<'static> {
    let text = title.trim();
    let label = safe(text).style(colors.modal.title);
    Line::from(label)
}

pub fn tabs(modal: &pank_gleam::contracts::Modal, colors: &Palette) -> Line<'static> {
    let mut line = Line::default();
    for (label, active) in &modal.tabs {
        if line.width() > 0 {
            let separator = safe(&modal.separator).style(colors.modal.border);
            line.push_span(separator);
        }
        let style = if *active {
            colors.modal.active
        } else {
            colors.modal.tab
        };
        let tab = safe(label).style(style);
        line.push_span(tab);
    }
    line
}

pub fn shortcuts(
    controls: &[(String, String)],
    colors: &Palette,
    width: usize,
) -> Vec<Line<'static>> {
    let mut rows = Vec::new();
    let mut line = Line::default();
    for (key, action) in controls {
        let key = safe(key).style(colors.modal.key);
        let label = safe(action).style(colors.modal.action);
        if line.width() > 0 {
            if line.width() + key.width() + label.width() + 5 > width {
                let row = line.centered();
                rows.push(row);
                line = Line::default();
            } else {
                line.push_span("    ");
            }
        }
        let separated = !key.content.is_empty() && !label.content.is_empty();
        line.push_span(key);
        if separated {
            line.push_span(" ");
        }
        line.push_span(label);
    }
    if line.width() > 0 {
        let row = line.centered();
        rows.push(row);
    }
    rows
}

pub fn selected(mut line: Line<'static>, colors: &Palette, width: usize) -> Line<'static> {
    let used = line.width();
    let pad = width.saturating_sub(used);
    let fill = " ".repeat(pad);
    line.push_span(fill);
    line.style(colors.modal.selected)
}
