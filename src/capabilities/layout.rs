use crate::{
    extensions::{self, Renderer},
    theme::{Palette, Spacing, layout},
    transcript::{Delivery, Row, Transcript},
};
use ratatui::{
    Frame,
    layout::Rect,
    style::Stylize as _,
    widgets::{Block, Padding, Paragraph, Wrap},
};
use std::borrow::Cow;

pub struct Labels {
    pub error: ratatui::style::Color,
    pub failed: String,
    pub pending: ratatui::style::Modifier,
}

fn surface_padding(area: Rect, horizontal: u16, vertical: u16) -> Padding {
    let max_x = area.width.saturating_sub(1).midpoint(0);
    let max_y = area.height.saturating_sub(1).midpoint(0);
    let x = horizontal.min(max_x);
    let y = vertical.min(max_y);
    Padding::symmetric(x, y)
}

fn surface(area: Rect, horizontal: u16, vertical: u16) -> Block<'static> {
    let padding = surface_padding(area, horizontal, vertical);
    Block::default().padding(padding)
}

fn markdown(
    renderer: &mut Renderer,
    source: &str,
    colors: &Palette,
    width: u16,
    padding: u16,
) -> Paragraph<'static> {
    let margin = padding.saturating_mul(2);
    let inner = width.saturating_sub(margin);
    let available = usize::from(inner);
    match extensions::markdown(renderer, source, colors, available) {
        Ok(lines) => Paragraph::new(lines),
        Err(error) => {
            let notice = error.to_string();
            Paragraph::new(notice)
        }
    }
}

fn user(
    renderer: &mut Renderer,
    value: &str,
    delivery: &Delivery,
    labels: &Labels,
    colors: &Palette,
    area: Rect,
) -> (Paragraph<'static>, u16) {
    let padding = 2;
    let failure = match delivery {
        Delivery::Failed(reason) => {
            let text = labels.failed.replace("%reason%", reason);
            Some(text)
        }
        Delivery::Queued | Delivery::Sending | Delivery::Sent => None,
    };
    let modifier = match delivery {
        Delivery::Queued | Delivery::Sending => labels.pending,
        Delivery::Failed(_) | Delivery::Sent => ratatui::style::Modifier::empty(),
    };
    let margin = padding * 2;
    let inner = area.width.saturating_sub(margin);
    let available = usize::from(inner);
    let mut lines = match extensions::markdown(renderer, value, colors, available) {
        Ok(lines) => lines,
        Err(error) => {
            let notice = error.to_string();
            vec![notice.into()]
        }
    };
    let status = failure.map(|text| ratatui::text::Line::from(text).fg(labels.error));
    let failed = status.is_some();
    lines.extend(status);
    let mut inset = surface_padding(area, padding, 1);
    if failed {
        inset.bottom = 0;
    }
    let panel = Block::default().padding(inset).bg(colors.code);
    let body = Paragraph::new(lines)
        .fg(colors.text)
        .bg(colors.code)
        .add_modifier(modifier)
        .block(panel);
    (body, padding)
}

fn response<'source>(
    value: &'source str,
    colors: &Palette,
    area: Rect,
    renderer: &mut Renderer,
) -> (Paragraph<'source>, u16) {
    let spec = match layout(value) {
        Ok(spec) => spec,
        Err(error) => {
            let notice = error.to_string();
            let body = Paragraph::new(notice);
            return (body, 0);
        }
    };
    let body = if spec.highlight {
        markdown(renderer, spec.body, colors, area.width, spec.horizontal)
    } else {
        Paragraph::new(spec.body)
    };
    let surface = surface(area, spec.horizontal, spec.vertical);
    let block = if spec.panel {
        let panel = surface.bg(colors.panel);
        body.fg(colors.text).bg(colors.panel).block(panel)
    } else {
        body.block(surface)
    };
    (block, spec.horizontal)
}

fn widget<'source>(
    row: &'source Row,
    labels: &Labels,
    colors: &Palette,
    area: Rect,
    renderer: &mut Renderer,
) -> (Paragraph<'source>, usize) {
    let (body, padding) = match row {
        Row::Notice(value) => {
            let text = value.trim_end_matches('\n');
            let notice = Paragraph::new(text);
            (notice, 0)
        }
        Row::User(value, delivery) => user(renderer, value, delivery, labels, colors, area),
        Row::Assistant(value) => response(value, colors, area, renderer),
    };
    let limit = area.width.saturating_sub(1).midpoint(0);
    let inset = padding.min(limit) * 2;
    let wrapped = body.wrap(Wrap { trim: false });
    let lines = wrapped.line_count(area.width - inset);
    (wrapped, lines)
}

pub fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    view: &Transcript,
    scroll: &mut crate::transcript::Scroll,
    colors: &Palette,
    (renderer, labels): (&mut Renderer, &Labels),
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
    let width = area.width.to_string();
    let page = usize::from(area.height);
    scroll.page = page;
    let end = view.rows.len() + view.queued.len();
    let (anchor, limit) = match scroll.position {
        Some(offset) => (scroll.anchor, page + offset + scroll.down + 1),
        None => (end, 0),
    };
    let window_start = anchor.saturating_sub(page + scroll.up);
    let rows = view
        .rows
        .iter()
        .chain(&view.queued)
        .skip(window_start)
        .take(anchor - window_start + limit)
        .map(|row| match row {
            Row::Assistant(message) => {
                let args = [message.as_str(), width.as_str()];
                let value = extensions::text(renderer, &args);
                let response_row = Row::Assistant(value);
                Cow::Owned(response_row)
            }
            Row::User(..) | Row::Notice(_) => Cow::Borrowed(row),
        })
        .collect::<Vec<_>>();
    let mut blocks = Vec::new();
    let mut total = 0_usize;
    let mut previous = false;
    let mut origin = 0;
    for (index, item) in rows.iter().enumerate() {
        if window_start + index == anchor {
            origin = total;
        }
        let row = item.as_ref();
        let panel = !matches!(row, Row::Notice(_));
        if panel && previous {
            total += usize::from(spacing.conversation);
        }
        previous = panel;
        let (block, count) = widget(row, labels, colors, area, renderer);
        blocks.push((total, count, block));
        total += count;
    }
    let bottom = total.saturating_sub(page);
    let position = match scroll.position {
        Some(offset) => (origin + offset).min(bottom),
        None => bottom,
    };
    let raised = scroll.up > 0;
    let moved = raised || scroll.down > 0;
    let top = position
        .saturating_sub(scroll.up)
        .saturating_add(scroll.down)
        .min(bottom);
    scroll.up = 0;
    scroll.down = 0;
    if moved {
        let anchored = top < bottom || (raised && bottom == 0);
        let located = anchored.then(|| locate(&blocks, top)).flatten();
        scroll.position = located.map(|(_, offset)| offset);
        if let Some((index, _)) = located {
            scroll.anchor = window_start + index;
        }
    }
    paint_blocks(frame, area, blocks, top, page);
}

fn locate(blocks: &[(usize, usize, Paragraph<'_>)], top: usize) -> Option<(usize, usize)> {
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

fn paint_blocks(
    frame: &mut Frame<'_>,
    area: Rect,
    blocks: Vec<(usize, usize, Paragraph<'_>)>,
    top: usize,
    page: usize,
) {
    for (start, count, block) in blocks {
        if start >= top + page {
            break;
        }
        if start + count <= top {
            continue;
        }
        let offset = top.saturating_sub(start);
        let y = start.saturating_sub(top);
        let height = (count - offset).min(page - y);
        let (Ok(y), Ok(height)) = (u16::try_from(y), u16::try_from(height)) else {
            break;
        };
        let rect = Rect::new(area.x, area.y + y, area.width, height);
        match u16::try_from(offset) {
            Ok(value) => {
                let visible = block.scroll((value, 0));
                frame.render_widget(visible, rect);
            }
            Err(error) => {
                let notice = format!("Message exceeds terminal scroll limit: {error}");
                let warning = Paragraph::new(notice);
                frame.render_widget(warning, rect);
            }
        }
    }
}

pub fn prompt(
    content: String,
    offset: u16,
    border: Option<(u16, ratatui::widgets::BorderType)>,
    colors: &Palette,
) -> Paragraph<'static> {
    let body = Paragraph::new(content).scroll((offset, 0)).fg(colors.text);
    let Some((padding, kind)) = border else {
        return body;
    };
    let inset = Padding::horizontal(padding);
    let style = ratatui::style::Style::default().fg(colors.border);
    let block = Block::bordered()
        .padding(inset)
        .border_type(kind)
        .border_style(style);
    body.block(block)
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
    use crate::capabilities::blocks::{Body, Height};
    match block.body {
        _ if !block.visible => 0,
        Body::Conversation | Body::Sized(_, Height::Fill) => block.gap,
        Body::Sized(_, Height::Auto) if height > 0 => block.gap.saturating_add(height),
        Body::Sized(_, Height::Auto | Height::Limit(_)) => 0,
    }
}

pub fn regions(area: Rect, items: &[(&crate::capabilities::blocks::Block, u16)]) -> Vec<Rect> {
    use crate::capabilities::blocks::{Body, Height};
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
