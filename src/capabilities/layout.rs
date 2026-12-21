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
    pub queued: String,
    pub sending: String,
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
    let (label, color) = match delivery {
        Delivery::Failed(reason) => {
            let text = labels.failed.replace("%reason%", reason);
            (Some(text), labels.error)
        }
        Delivery::Queued => {
            let text = labels.queued.clone();
            (Some(text), colors.muted)
        }
        Delivery::Sending => {
            let text = labels.sending.clone();
            (Some(text), colors.muted)
        }
        Delivery::Sent => (None, colors.muted),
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
    let status = label.map(|text| ratatui::text::Line::from(text).fg(color));
    let labelled = status.is_some();
    lines.extend(status);
    let mut inset = surface_padding(area, padding, 1);
    if labelled {
        inset.bottom = 0;
    }
    let panel = Block::default().padding(inset).bg(colors.code);
    let body = Paragraph::new(lines)
        .fg(colors.text)
        .bg(colors.code)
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
        Some(offset) => (scroll.anchor, page + offset + 1),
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
    let top = position.saturating_sub(scroll.up);
    scroll.up = 0;
    scroll.position = None;
    if top < bottom {
        let mut before = 0;
        for (index, (line, count, _)) in blocks.iter().enumerate() {
            if line + count > top {
                scroll.anchor = window_start + index;
                scroll.position = Some(top - before);
                break;
            }
            before = line + count;
        }
    }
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

pub fn regions(area: Rect, order: &str, sizes: [u16; 4]) -> std::io::Result<[Rect; 5]> {
    use ratatui::layout::{Constraint, Layout};
    let names = ["conversation", "gap", "activity", "prompt", "footer"];
    let slots = order.split_whitespace().collect::<Vec<_>>();
    let mut positions = Vec::new();
    for name in names {
        let missing = std::io::Error::other("Invalid interface row order");
        let index = slots.iter().position(|item| *item == name).ok_or(missing)?;
        positions.push(index);
    }
    let constraints = slots.iter().map(|name| match *name {
        "conversation" => Constraint::Fill(1),
        "gap" => Constraint::Length(sizes[0]),
        "activity" => Constraint::Length(sizes[1]),
        "prompt" => Constraint::Length(sizes[2]),
        "footer" => Constraint::Length(sizes[3]),
        _ => Constraint::Length(0),
    });
    let sections = Layout::vertical(constraints).split(area);
    let mut regions = Vec::new();
    for index in positions {
        let missing = std::io::Error::other("Missing interface region");
        let region = sections.get(index).ok_or(missing)?;
        regions.push(*region);
    }
    regions.try_into().map_err(|invalid: Vec<Rect>| {
        let reason = format!("Invalid regions: {invalid:?}");
        std::io::Error::other(reason)
    })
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
