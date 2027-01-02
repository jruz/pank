use super::render;
use crate::{
    theme::{Palette, Spacing},
    transcript::{Delivery, Row, Transcript},
};
use pank_gleam::contracts::chat;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Style, Stylize as _},
    text::{Line, Text},
    widgets::{Block, Padding, Paragraph, Wrap},
};
use std::collections::{HashMap, HashSet};

const SECTION_LINES: usize = 64;

#[derive(PartialEq, Eq)]
struct Stamp {
    colors: Palette,
    labels: Labels,
    output: Option<chat::ConversationOutput>,
    size: ratatui::layout::Size,
}

struct Message {
    destinations: render::Destinations,
    inset: Padding,
    lines: Vec<Line<'static>>,
    style: Style,
}

#[derive(Clone)]
struct Prepared {
    destinations: std::sync::Arc<render::Destinations>,
    height: usize,
    inset: Padding,
    sections: Vec<(usize, usize, Paragraph<'static>)>,
    style: Style,
}

#[derive(Default)]
pub struct Cache {
    hyperlinks: bool,
    rows: HashMap<Row, Prepared>,
    stamp: Option<Stamp>,
    visible: Vec<(Rect, std::sync::Arc<render::Destinations>)>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Labels {
    pub error: ratatui::style::Color,
    pub failed: String,
    pub pending: Vec<render::Role>,
    pub refusal_hint: String,
}

fn surface_padding(area: Rect, horizontal: u16, vertical: u16) -> Padding {
    let max_x = area.width.saturating_sub(1).midpoint(0);
    let max_y = area.height.saturating_sub(1).midpoint(0);
    let x = horizontal.min(max_x);
    let y = vertical.min(max_y);
    Padding::symmetric(x, y)
}

fn plain(text: &str) -> Vec<Line<'static>> {
    let owned = text.to_owned();
    Text::from(owned).lines
}

fn render_content(
    node: &chat::Node,
    colors: &Palette,
    width: u16,
    padding: u16,
) -> render::Document {
    let margin = padding.saturating_mul(2);
    let inner = width.saturating_sub(margin);
    let available = usize::from(inner);
    match render::node(node, colors, available) {
        Ok(document) => document,
        Err(error) => {
            let notice = error.to_string();
            render::Document {
                lines: plain(&notice),
                destinations: render::Destinations::new(),
            }
        }
    }
}

fn user(
    rendered: Option<&chat::Node>,
    value: &str,
    delivery: &Delivery,
    labels: &Labels,
    colors: &Palette,
    area: Rect,
) -> Message {
    let padding = 2;
    let failure = match delivery {
        Delivery::Failed(reason) | Delivery::Refused(reason) => {
            let text = labels.failed.replace("%reason%", reason);
            Some(text)
        }
        Delivery::Cancelled | Delivery::Queued | Delivery::Sending | Delivery::Sent => None,
    };
    let decoration = match delivery {
        Delivery::Queued | Delivery::Sending => render::combined(&labels.pending, colors),
        Delivery::Cancelled | Delivery::Failed(_) | Delivery::Refused(_) | Delivery::Sent => {
            Style::new()
        }
    };
    let render::Document {
        mut lines,
        destinations,
    } = match rendered {
        Some(node) => render_content(node, colors, area.width, padding),
        None => render::Document {
            lines: plain(value),
            destinations: render::Destinations::new(),
        },
    };
    for span in lines.iter_mut().flat_map(|line| &mut line.spans) {
        span.style = span.style.patch(decoration);
    }
    let status = failure.map(|text| Line::from(text).fg(labels.error));
    let failed = status.is_some();
    lines.extend(status);
    if matches!(delivery, Delivery::Refused(_)) {
        let hint = labels.refusal_hint.clone();
        let line = Line::from(hint);
        lines.push(line);
    }
    let mut inset = surface_padding(area, padding, 1);
    if failed {
        inset.bottom = 0;
    }
    let style = colors.user.patch(decoration);
    Message {
        destinations,
        inset,
        lines,
        style,
    }
}

fn assistant(
    rendered: Option<(chat::ResponseFrame, &chat::Node)>,
    value: &str,
    colors: &Palette,
    area: Rect,
) -> Message {
    let Some((spec, node)) = rendered else {
        return Message {
            destinations: render::Destinations::new(),
            inset: surface_padding(area, 2, 1),
            lines: plain(value),
            style: colors.assistant,
        };
    };
    let render::Document {
        lines,
        destinations,
    } = if spec.highlight {
        render_content(node, colors, area.width, spec.horizontal)
    } else {
        render::Document {
            lines: plain(value),
            destinations: render::Destinations::new(),
        }
    };
    let style = if spec.panel {
        colors.assistant
    } else {
        Style::new()
    };
    Message {
        destinations,
        inset: surface_padding(area, spec.horizontal, spec.vertical),
        lines,
        style,
    }
}

fn notice(value: &str) -> Message {
    let text = value.trim_end_matches('\n');
    Message {
        destinations: render::Destinations::new(),
        inset: Padding::ZERO,
        lines: plain(text),
        style: Style::new(),
    }
}

fn prepare(message: Message, width: u16) -> Prepared {
    let Message {
        destinations,
        inset,
        lines,
        style,
    } = message;
    let inner = width.saturating_sub(inset.left + inset.right);
    let mut height = usize::from(inset.top);
    let mut sections = Vec::new();
    for chunk in lines.chunks(SECTION_LINES) {
        let content = chunk.to_vec();
        let body = wrapped(content).style(style);
        let count = body.line_count(inner);
        sections.push((height, count, body));
        height += count;
    }
    height += usize::from(inset.bottom);
    Prepared {
        destinations: destinations.into(),
        height,
        inset,
        sections,
        style,
    }
}

fn card_inset(area: Rect) -> Padding {
    surface_padding(area, 1, 1)
}

fn footer(output: &chat::ConversationOutput, colors: &Palette, area: Rect) -> Option<Prepared> {
    let chat::RenderedItem::Assistant { footer, .. } = output.items.last()? else {
        return None;
    };
    if matches!(footer, chat::Node::Empty) {
        return None;
    }
    let inset = card_inset(area);
    let document = render_content(footer, colors, area.width, inset.left);
    let message = Message {
        destinations: document.destinations,
        inset,
        lines: document.lines,
        style: Style::new(),
    };
    let prepared = prepare(message, area.width);
    Some(prepared)
}

fn widget(
    id: usize,
    row: &Row,
    labels: &Labels,
    colors: &Palette,
    area: Rect,
    output: Option<&chat::ConversationOutput>,
) -> Prepared {
    let message = match row {
        Row::Preview(inner) => return widget(id, inner, labels, colors, area, output),
        Row::Compaction(value) => {
            let body = value.clone();
            let style = Style::new().fg(colors.muted).italic();
            let line = Line::styled(body, style);
            Message {
                destinations: render::Destinations::new(),
                inset: surface_padding(area, 1, 1),
                lines: vec![line],
                style: Style::new(),
            }
        }
        Row::Cards(rows) => {
            let children = rows.clone();
            let content = chat::Node::Column(children);
            let document = render_content(&content, colors, area.width, 0);
            Message {
                destinations: document.destinations,
                inset: Padding::ZERO,
                lines: document.lines,
                style: Style::new(),
            }
        }
        Row::Notice(value) => notice(value),
        Row::User(value, delivery) => {
            let rendered = output.and_then(|data| {
                data.items.iter().find_map(|item| match item {
                    chat::RenderedItem::User {
                        id: item_id,
                        content,
                    } if *item_id == id => Some(content),
                    chat::RenderedItem::User { .. } | chat::RenderedItem::Assistant { .. } => None,
                })
            });
            user(rendered, value, delivery, labels, colors, area)
        }
        Row::Assistant(value) => {
            let rendered = output.and_then(|data| {
                data.items.iter().find_map(|item| match item {
                    chat::RenderedItem::Assistant {
                        id: item_id,
                        frame,
                        content,
                        ..
                    } if *item_id == id => Some((*frame, content)),
                    chat::RenderedItem::User { .. } | chat::RenderedItem::Assistant { .. } => None,
                })
            });
            assistant(rendered, value, colors, area)
        }
    };
    prepare(message, area.width)
}

fn paint_messages(
    cache: &mut Cache,
    frame: &mut Frame<'_>,
    area: Rect,
    messages: Vec<(usize, usize, Prepared)>,
    top: usize,
) {
    for (start, height, message) in messages {
        let background = Block::new().style(message.style);
        render::block(frame, area, (start, height, background), top);
        let inset = message.inset;
        let width = area.width.saturating_sub(inset.left + inset.right);
        let inner = Rect::new(area.x + inset.left, area.y, width, area.height);
        let sections = message
            .sections
            .into_iter()
            .map(|(offset, count, body)| (start + offset, count, body))
            .collect();
        render::stack(frame, inner, sections, top);
        if !message.destinations.is_empty() {
            let rows = usize::from(area.height);
            let y = start.saturating_sub(top).min(rows);
            let end = (start + height).saturating_sub(top).min(rows);
            let range = (area.y..area.bottom()).skip(y).take(end - y);
            for row in range {
                let line = Rect::new(inner.x, row, inner.width, 1);
                cache
                    .visible
                    .push((line, std::sync::Arc::clone(&message.destinations)));
            }
        }
    }
}

fn refresh(
    cache: &mut Cache,
    output: Option<&chat::ConversationOutput>,
    labels: &Labels,
    colors: &Palette,
    area: Rect,
) {
    let stamp = Stamp {
        colors: colors.clone(),
        labels: labels.clone(),
        output: output.cloned(),
        size: area.as_size(),
    };
    if cache.stamp.as_ref() != Some(&stamp) {
        cache.rows.clear();
        cache.stamp = Some(stamp);
    }
}

fn content(row: &Row) -> &Row {
    match row {
        Row::Preview(inner) => content(inner),
        Row::Assistant(_) | Row::Cards(_) | Row::Compaction(_) | Row::Notice(_) | Row::User(..) => {
            row
        }
    }
}

fn visible_window(view: &Transcript, page: usize) -> (usize, usize) {
    let scroll = &view.scroll;
    let end = view.rows.len() + view.queued.len();
    let (anchor, limit) = match scroll.position {
        Some(offset) => (scroll.anchor, page + offset + scroll.down + 1),
        None => (end, 0),
    };
    let start = anchor.saturating_sub(page + scroll.up);
    let count = anchor - start + limit;
    (start, count)
}

#[must_use]
pub fn conversation_snapshot(
    view: &Transcript,
    area: ratatui::layout::Size,
    spacing: &Spacing,
    show_age: bool,
) -> chat::ConversationSnapshot {
    let limit_x = area.width.saturating_sub(1).midpoint(0);
    let horizontal = spacing.margin.min(limit_x);
    let padding = horizontal.saturating_mul(2);
    let width = area.width.saturating_sub(padding);
    if width == 0 {
        return chat::ConversationSnapshot { items: Vec::new() };
    }
    let height = usize::from(area.height);
    let page = view.scroll.page.max(height);
    let (start, count) = visible_window(view, page);
    let items = view
        .rows
        .iter()
        .chain(&view.queued)
        .map(content)
        .enumerate()
        .skip(start)
        .take(count)
        .filter_map(|(id, row)| match row {
            Row::User(value, _) => {
                let blocks = render::markdown_blocks(value);
                Some(chat::ConversationItem::User { id, blocks })
            }
            Row::Assistant(value) => {
                let blocks = render::markdown_blocks(value);
                let latest = id + 1 == view.rows.len() && view.queued.is_empty();
                let elapsed_minutes = if show_age && latest {
                    view.received.and_then(|received| {
                        let elapsed = crate::facts::clock()?.checked_sub(received)?;
                        elapsed.checked_div(60)
                    })
                } else {
                    None
                };
                Some(chat::ConversationItem::Assistant {
                    id,
                    width,
                    blocks,
                    elapsed_minutes,
                })
            }
            Row::Preview(_) | Row::Compaction(_) | Row::Cards(_) | Row::Notice(_) => None,
        })
        .collect();
    chat::ConversationSnapshot { items }
}

pub fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    view: &Transcript,
    scroll: &mut crate::transcript::Scroll,
    colors: &Palette,
    (output, cache, labels): (Option<&chat::ConversationOutput>, &mut Cache, &Labels),
    spacing: &Spacing,
) {
    let limit_x = area.width.saturating_sub(1).midpoint(0);
    let horizontal = spacing.margin.min(limit_x);
    let area = area.inner(ratatui::layout::Margin {
        horizontal,
        vertical: 0,
    });
    if area.width == 0 {
        return;
    }
    refresh(cache, output, labels, colors, area);
    let page = usize::from(area.height);
    scroll.page = page;
    let (window_start, count) = visible_window(view, page);
    let end = view.rows.len() + view.queued.len();
    let anchor = match scroll.position {
        Some(_) => scroll.anchor,
        None => end,
    };
    let rows = view
        .rows
        .iter()
        .chain(&view.queued)
        .map(content)
        .skip(window_start)
        .take(count)
        .collect::<Vec<_>>();
    let current = rows.iter().copied().collect::<HashSet<_>>();
    cache.rows.retain(|row, _| current.contains(row));
    let mut blocks = Vec::new();
    let mut total = 0_usize;
    let mut previous = false;
    let mut origin = 0;
    for (index, row) in rows.iter().copied().enumerate() {
        let id = window_start + index;
        if id == anchor || scroll.incoming == Some(id) {
            origin = total;
        }
        let panel = !matches!(row, Row::Notice(_) | Row::Cards(_) | Row::Compaction(_));
        if panel && previous {
            total += usize::from(spacing.conversation);
        }
        previous = panel;
        let prepared = if let Some(prepared) = cache.rows.get(row) {
            prepared.clone()
        } else {
            let prepared = widget(id, row, labels, colors, area, output);
            let key = row.clone();
            let stored = prepared.clone();
            cache.rows.insert(key, stored);
            prepared
        };
        let height = prepared.height;
        if scroll.incoming == Some(id) && height > page && page > 0 {
            scroll.anchor = id;
            scroll.position = Some(total - origin);
            scroll.incoming = None;
        }
        blocks.push((total, height, prepared));
        total += height;
    }
    if let Some(prepared) = output.and_then(|data| footer(data, colors, area)) {
        let height = prepared.height;
        blocks.push((total, height, prepared));
        total += height;
    }
    let top = viewport(scroll, &blocks, window_start, total, origin);
    if !scroll.below {
        scroll.seen = view.rows.len();
    }
    let selected = scroll.anchor.saturating_sub(window_start);
    let marker = blocks
        .get(selected)
        .map(|(start, height, _)| *start..*start + height);
    paint_messages(cache, frame, area, blocks, top);
    if scroll.reading
        && let Some(range) = marker
    {
        highlight(frame, area, top, range, colors);
    }
}

fn highlight(
    frame: &mut Frame<'_>,
    area: Rect,
    top: usize,
    range: std::ops::Range<usize>,
    colors: &Palette,
) {
    let x = area.x.saturating_sub(1);
    for (offset, y) in (area.y..area.bottom()).enumerate() {
        if range.contains(&(top + offset)) {
            let cell = &mut frame.buffer_mut()[(x, y)];
            if cell.symbol() == " " {
                cell.set_symbol("\u{258f}").set_fg(colors.warning);
            }
        }
    }
}

pub fn enable_hyperlinks(cache: &mut Cache, enabled: bool) {
    cache.hyperlinks = enabled;
}

pub fn hyperlinks(frame: &mut Frame<'_>, cache: &mut Cache) {
    use ratatui::buffer::CellDiffOption;
    use unicode_width::UnicodeWidthStr as _;
    for (line, destinations) in cache.visible.drain(..) {
        for position in line.positions() {
            let cell = &mut frame.buffer_mut()[position];
            let marker = std::mem::take(&mut cell.underline_color);
            if cache.hyperlinks
                && let Some(url) = destinations.get(&marker)
            {
                let symbol = cell.symbol();
                let width = if symbol.width() == 2 {
                    std::num::NonZeroU16::new(2)
                } else {
                    Some(std::num::NonZeroU16::MIN)
                };
                let linked = format!("\x1b]8;;{url}\x1b\\{symbol}\x1b]8;;\x1b\\");
                cell.set_symbol(&linked);
                if let Some(width) = width {
                    cell.diff_option = CellDiffOption::ForcedWidth(width);
                }
            }
        }
    }
}

fn viewport(
    scroll: &mut crate::transcript::Scroll,
    blocks: &[(usize, usize, Prepared)],
    window_start: usize,
    total: usize,
    origin: usize,
) -> usize {
    let bottom = total.saturating_sub(scroll.page);
    let limit = if scroll.reading {
        bottom.max(origin)
    } else {
        bottom
    };
    let position = match scroll.position {
        Some(offset) => (origin + offset).min(limit),
        None => bottom,
    };
    let raised = scroll.up > 0;
    let moved = raised || scroll.down > 0;
    let top = position
        .saturating_sub(scroll.up)
        .saturating_add(scroll.down)
        .min(limit);
    scroll.up = 0;
    scroll.down = 0;
    if moved {
        let anchored = scroll.reading || top < bottom || (raised && bottom == 0);
        let located = anchored.then(|| locate(blocks, top)).flatten();
        scroll.position = located.map(|(_, offset)| offset);
        if let Some((index, _)) = located {
            scroll.anchor = window_start + index;
        }
    }
    scroll.below = top < bottom;
    top
}

fn locate(blocks: &[(usize, usize, Prepared)], top: usize) -> Option<(usize, usize)> {
    let index = blocks
        .iter()
        .position(|(start, count, _)| start + count > top)?;
    let before = blocks
        .iter()
        .take(index)
        .next_back()
        .map_or(0, |(start, count, _)| start + count);
    let anchor = (index, top - before);
    Some(anchor)
}

pub fn prompt(
    content: String,
    offset: u16,
    border: Option<(u16, ratatui::widgets::BorderType)>,
    highlighted: bool,
    colors: &Palette,
) -> Paragraph<'static> {
    let body = Paragraph::new(content)
        .scroll((offset, 0))
        .style(colors.input);
    let Some((padding, kind)) = border else {
        return body;
    };
    let inset = Padding::horizontal(padding);
    let style = if highlighted {
        colors.border.fg(colors.warning)
    } else {
        colors.border
    };
    let block = Block::bordered()
        .padding(inset)
        .border_type(kind)
        .border_style(style);
    body.block(block)
}

pub fn completion(frame: &mut Frame<'_>, border: Option<Rect>, menu: Vec<Line<'static>>) {
    let Some(region) = border else { return };
    let available = usize::from(region.y);
    let height = menu.iter().take(available).fold(0_u16, |rows, _| rows + 1);
    let bounds = Rect::new(region.x, region.y - height, region.width, height);
    frame.render_widget(ratatui::widgets::Clear, bounds);
    let text = Text::from(menu);
    frame.render_widget(text, bounds);
}

pub fn border_row(border: Rect) -> Rect {
    let margin = ratatui::layout::Margin {
        horizontal: 2,
        vertical: 0,
    };
    let inner = border.inner(margin);
    Rect { height: 1, ..inner }
}

pub fn caption_room(row: Rect) -> u16 {
    row.width.saturating_sub(2)
}

fn caption_width(line: &Line<'_>, row: Rect) -> Result<u16, std::num::TryFromIntError> {
    let content = line.width();
    if content == 0 || caption_room(row) == 0 {
        return Ok(0);
    }
    let room = usize::from(row.width);
    let width = room.min(content + 2);
    u16::try_from(width)
}

fn paint_caption(frame: &mut Frame<'_>, area: Rect, line: Line<'static>) {
    let margin = ratatui::layout::Margin {
        horizontal: 1,
        vertical: 0,
    };
    let content = area.inner(margin);
    frame.render_widget(ratatui::widgets::Clear, area);
    frame.render_widget(line, content);
}

pub fn left_caption(
    frame: &mut Frame<'_>,
    row: Rect,
    line: Line<'static>,
) -> Result<Rect, std::num::TryFromIntError> {
    let width = caption_width(&line, row)?;
    if width == 0 {
        return Ok(row);
    }
    let area = Rect { width, ..row };
    paint_caption(frame, area, line);
    let taken = row.width.min(width + 1);
    Ok(Rect {
        x: row.x + taken,
        width: row.width - taken,
        ..row
    })
}

pub fn right_caption(
    frame: &mut Frame<'_>,
    row: Rect,
    line: Line<'static>,
) -> Result<Option<Rect>, std::num::TryFromIntError> {
    let width = caption_width(&line, row)?;
    if width == 0 {
        return Ok(None);
    }
    let area = Rect {
        x: row.right() - width,
        width,
        ..row
    };
    paint_caption(frame, area, line);
    let painted = Some(area);
    Ok(painted)
}

pub fn clipped(rows: Vec<Line<'static>>) -> Paragraph<'static> {
    Paragraph::new(rows)
}

pub fn wrapped<'content, Content>(content: Content) -> Paragraph<'content>
where
    Content: Into<ratatui::text::Text<'content>>,
{
    Paragraph::new(content).wrap(Wrap { trim: false })
}

pub fn messages(
    frame: &mut Frame<'_>,
    area: Rect,
    (body, rows): (Paragraph<'static>, u16),
    offset: u16,
    overflow: &str,
    colors: &Palette,
) -> crate::feedback::Viewport {
    if rows <= area.height {
        frame.render_widget(body, area);
        return crate::feedback::Viewport {
            area,
            ..crate::feedback::Viewport::default()
        };
    }
    let footer = u16::from(area.height > 1);
    let page = area.height - footer;
    let limit = rows - page;
    let offset = offset.min(limit);
    let above = offset.to_string();
    let below = (limit - offset).to_string();
    let hint = overflow
        .replace("%above%", &above)
        .replace("%below%", &below);
    let content = Rect::new(area.x, area.y, area.width, page);
    let status = Rect::new(area.x, area.y + page, area.width, footer);
    let visible = body.scroll((offset, 0));
    let indicator = Paragraph::new(hint).fg(colors.muted);
    frame.render_widget(visible, content);
    frame.render_widget(indicator, status);
    crate::feedback::Viewport {
        area,
        limit,
        offset,
    }
}

fn reserved((block, height): (&crate::capabilities::blocks::Block, u16)) -> u16 {
    use crate::capabilities::blocks::Body;
    use pank_gleam::contracts::layout::Height;
    match block.body {
        _ if !block.visible => 0,
        Body::Conversation | Body::Sized(_, Height::Fill) => block.gap,
        Body::Sized(_, Height::Auto) if height > 0 => block.gap.saturating_add(height),
        Body::Sized(_, Height::Auto | Height::Limit(_)) => 0,
    }
}

pub fn regions(area: Rect, items: &[(&crate::capabilities::blocks::Block, u16)]) -> Vec<Rect> {
    use crate::capabilities::blocks::Body;
    use pank_gleam::contracts::layout::Height;
    use ratatui::layout as geometry;
    let fixed = items
        .iter()
        .copied()
        .map(reserved)
        .fold(0, u16::saturating_add);
    let mut spare = area.height.saturating_sub(fixed);
    let mut constraints = Vec::new();
    for (block, height) in items {
        let size = match block.body {
            _ if !block.visible => geometry::Constraint::Length(0),
            Body::Conversation | Body::Sized(_, Height::Fill) => geometry::Constraint::Fill(1),
            Body::Sized(_, Height::Auto) => geometry::Constraint::Length(*height),
            Body::Sized(_, Height::Limit(limit)) => {
                let room = spare.saturating_sub(block.gap);
                let rows = limit.get().min(*height).min(room);
                if rows > 0 {
                    spare -= block.gap + rows;
                }
                geometry::Constraint::Length(rows)
            }
        };
        let collapsed = size == geometry::Constraint::Length(0);
        let gap = if collapsed { 0 } else { block.gap };
        constraints.extend([geometry::Constraint::Length(gap), size]);
    }
    geometry::Layout::vertical(constraints)
        .split(area)
        .iter()
        .skip(1)
        .step_by(2)
        .copied()
        .collect()
}

pub fn paint<W>(frame: &mut Frame<'_>, area: Rect, widget: W)
where
    W: ratatui::widgets::Widget,
{
    frame.render_widget(widget, area);
}
pub fn paragraph<'source, T>(frame: &mut Frame<'_>, area: Rect, value: T)
where
    T: Into<ratatui::text::Text<'source>>,
{
    let body = Paragraph::new(value);
    frame.render_widget(body, area);
}
