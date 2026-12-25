use ratatui::{buffer, layout, style};

#[derive(Clone, Copy, Debug)]
pub enum Action {
    Cancel,
    Copy,
    Extend,
    Ignore,
    Start,
}

#[derive(Clone, Copy, Debug)]
pub enum Gesture {
    Latest,
    Select(Action),
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Invalid mouse action: {0}")]
    Invalid(String),
    #[error("Selection cell outside the frame: {0:?}")]
    Missing(layout::Position),
    #[error("Invalid selection style: {0}")]
    Style(String),
}

#[derive(Clone, Copy, Debug)]
pub enum Range {
    Dragging(layout::Position, layout::Position),
    Selected(layout::Position, layout::Position),
}

#[derive(Default)]
pub struct Selection {
    pub range: Option<Range>,
    pub surface: buffer::Buffer,
}

pub fn gesture(value: &str) -> Result<Gesture, Error> {
    if value == "bottom" {
        return Ok(Gesture::Latest);
    }
    let action = action(value)?;
    let gesture = Gesture::Select(action);
    Ok(gesture)
}

fn action(value: &str) -> Result<Action, Error> {
    match value {
        "start" => Ok(Action::Start),
        "extend" => Ok(Action::Extend),
        "copy" => Ok(Action::Copy),
        "cancel" => Ok(Action::Cancel),
        "ignore" => Ok(Action::Ignore),
        _ => {
            let detail = value.to_owned();
            let error = Error::Invalid(detail);
            Err(error)
        }
    }
}

pub fn style(value: &str) -> Result<style::Modifier, Error> {
    let Some(modifier) = style::Modifier::from_name(value) else {
        let detail = value.to_owned();
        let error = Error::Style(detail);
        return Err(error);
    };
    Ok(modifier)
}

fn bounds(range: Range) -> Option<(layout::Position, layout::Position)> {
    let (anchor, pointer) = match range {
        Range::Dragging(anchor, pointer) | Range::Selected(anchor, pointer) => (anchor, pointer),
    };
    if anchor == pointer {
        return None;
    }
    if (anchor.y, anchor.x) < (pointer.y, pointer.x) {
        Some((anchor, pointer))
    } else {
        Some((pointer, anchor))
    }
}

fn cell(source: &buffer::Buffer, point: layout::Position) -> Result<buffer::Cell, Error> {
    let Some(found) = source.cell(point) else {
        let error = Error::Missing(point);
        return Err(error);
    };
    let copy = found.clone();
    Ok(copy)
}

pub fn capture(
    frame: &mut ratatui::Frame<'_>,
    area: layout::Rect,
    selection: &Selection,
    modifier: style::Modifier,
    loading: bool,
) -> Result<Option<buffer::Buffer>, Error> {
    if loading {
        let released = release(selection);
        return Ok(released);
    }
    let visible = frame.area();
    let area = area.intersection(visible);
    if anchor(selection).is_some() {
        hold(selection, frame, area);
        highlight(selection, frame, area, modifier);
        return Ok(None);
    }
    let source = frame.buffer_mut();
    let content = area
        .positions()
        .map(|point| cell(source, point))
        .collect::<Result<_, _>>()?;
    let surface = buffer::Buffer { area, content };
    if surface == selection.surface {
        highlight(selection, frame, area, modifier);
        return Ok(None);
    }
    let changed = Some(surface);
    Ok(changed)
}

fn release(selection: &Selection) -> Option<buffer::Buffer> {
    let stored = !selection.surface.area.is_empty();
    stored.then(buffer::Buffer::default)
}

pub fn replace(selection: &mut Selection, surface: buffer::Buffer) {
    selection.range = None;
    selection.surface = surface;
}

fn contains(start: layout::Position, end: layout::Position, point: layout::Position) -> bool {
    (point.y, point.x) >= (start.y, start.x) && (point.y, point.x) <= (end.y, end.x)
}

fn row(area: layout::Rect, start: layout::Position, end: layout::Position, y: u16) -> layout::Rect {
    let left = if y == start.y { start.x } else { area.left() };
    let right = if y == end.y {
        end.x.saturating_add(1)
    } else {
        area.right()
    };
    let width = right.saturating_sub(left);
    layout::Rect::new(left, y, width, 1)
}

fn hold(selection: &Selection, frame: &mut ratatui::Frame<'_>, area: layout::Rect) {
    let stored = &selection.surface;
    let mut held = buffer::Buffer::empty(area);
    area.positions()
        .zip(&mut held.content)
        .filter_map(|(point, target)| stored.cell(point).map(|source| (source, target)))
        .for_each(|(source, target)| target.clone_from(source));
    frame.buffer_mut().merge(&held);
}

fn highlight(
    selection: &Selection,
    frame: &mut ratatui::Frame<'_>,
    area: layout::Rect,
    modifier: style::Modifier,
) {
    let Some((start, end)) = selection.range.and_then(bounds) else {
        return;
    };
    let stored = selection.surface.area;
    (start.y..=end.y)
        .map(|y| row(stored, start, end, y))
        .map(|rect| rect.intersection(area))
        .for_each(|rect| {
            frame.buffer_mut().set_style(rect, modifier);
        });
}

fn visible(cells: &[buffer::Cell], left: u16) -> impl Iterator<Item = (u16, &str)> {
    let origin = usize::from(left);
    cells
        .iter()
        .zip(left..)
        .scan(origin, |covered, (cell, x)| {
            let symbol = cell.symbol();
            let column = usize::from(x);
            let shown = column >= *covered;
            if shown {
                let width = unicode_width::UnicodeWidthStr::width(symbol);
                *covered = column + width;
            }
            let entry = shown.then_some((x, symbol));
            Some(entry)
        })
        .flatten()
}

fn line(
    cells: &[buffer::Cell],
    left: u16,
    y: u16,
    start: layout::Position,
    end: layout::Position,
) -> String {
    let line: String = visible(cells, left)
        .filter(|(x, _)| {
            let point = layout::Position::new(*x, y);
            contains(start, end, point)
        })
        .map(|(_, symbol)| symbol)
        .collect();
    line.trim_end().to_owned()
}

fn indent(line: &str) -> usize {
    line.chars().take_while(|ch| ch.is_whitespace()).count()
}

fn text(
    surface: &buffer::Buffer,
    width: std::num::NonZeroU16,
    start: layout::Position,
    end: layout::Position,
) -> String {
    let area = surface.area;
    let size = std::num::NonZeroUsize::from(width);
    let length = size.get();
    let left = area.left();
    let right = area.right();
    let prefix = area
        .positions()
        .zip(&surface.content)
        .filter(|(point, _)| point.y == start.y && point.x < start.x)
        .any(|(_, cell)| !cell.symbol().trim().is_empty());
    let rows = start.y..=end.y;
    let selected = surface
        .content
        .chunks(length)
        .zip(area.top()..)
        .filter(|(_, y)| rows.contains(y));
    let full = selected.clone().map(|(cells, y)| {
        let first = layout::Position::new(left, y);
        let last = layout::Position::new(right, y);
        line(cells, left, y, first, last)
    });
    let Some(margin) = full
        .filter(|line| !line.is_empty())
        .map(|line| indent(&line))
        .min()
    else {
        return String::new();
    };
    selected
        .map(|(cells, y)| {
            if prefix && y == start.y {
                return line(cells, left, y, start, end);
            }
            let first = layout::Position::new(left, y);
            let content = line(cells, left, y, first, end);
            content.chars().skip(margin).collect()
        })
        .collect::<Vec<String>>()
        .join("\n")
        .trim_matches('\n')
        .to_owned()
}

fn anchor(selection: &Selection) -> Option<layout::Position> {
    match selection.range? {
        Range::Dragging(anchor, _) => Some(anchor),
        Range::Selected(..) => None,
    }
}

fn pointer(area: layout::Rect, point: layout::Position) -> layout::Position {
    let left = area.left();
    let top = area.top();
    let right = area.right().saturating_sub(1).max(left);
    let bottom = area.bottom().saturating_sub(1).max(top);
    let x = point.x.clamp(left, right);
    let y = point.y.clamp(top, bottom);
    layout::Position::new(x, y)
}

fn selected(
    surface: &buffer::Buffer,
    start: layout::Position,
    point: layout::Position,
) -> Option<(layout::Position, String)> {
    let area = surface.area;
    let width = std::num::NonZeroU16::new(area.width)?;
    let end = pointer(area, point);
    let range = Range::Selected(start, end);
    let (first, last) = bounds(range)?;
    let value = text(surface, width, first, last);
    (!value.is_empty()).then_some((end, value))
}

fn copy(selection: &mut Selection, point: layout::Position) -> Option<String> {
    let start = anchor(selection)?;
    let Some((end, value)) = selected(&selection.surface, start, point) else {
        selection.range = None;
        return None;
    };
    let range = Range::Selected(start, end);
    selection.range = Some(range);
    Some(value)
}

pub fn cancel(selection: &mut Selection) {
    if anchor(selection).is_some() {
        selection.range = None;
    }
}

pub fn update(
    selection: &mut Selection,
    action: Action,
    point: layout::Position,
) -> Option<String> {
    match action {
        Action::Start => {
            let range = Range::Dragging(point, point);
            selection.range = selection.surface.area.contains(point).then_some(range);
            None
        }
        Action::Extend => {
            let start = anchor(selection)?;
            let end = pointer(selection.surface.area, point);
            let range = Range::Dragging(start, end);
            selection.range = Some(range);
            None
        }
        Action::Copy => copy(selection, point),
        Action::Cancel => {
            cancel(selection);
            None
        }
        Action::Ignore => None,
    }
}
