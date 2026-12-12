use crate::{
    extensions::{self, Renderer},
    theme::{Palette, Spacing, layout},
    transcript::{Row, Transcript},
};
use ratatui::{
    Frame,
    layout::Rect,
    style::Stylize as _,
    widgets::{Block, Padding, Paragraph, Wrap},
};
use std::borrow::Cow;
fn surface(area: Rect, horizontal: u16, vertical: u16) -> Block<'static> {
    let max_x = area.width.saturating_sub(1).midpoint(0);
    let max_y = area.height.saturating_sub(1).midpoint(0);
    let x = horizontal.min(max_x);
    let y = vertical.min(max_y);
    let padding = Padding::symmetric(x, y);
    Block::default().padding(padding)
}

fn response<'source>(
    value: &'source str,
    colors: &Palette,
    area: Rect,
    renderer: &mut Renderer,
) -> Paragraph<'source> {
    let spec = match layout(value) {
        Ok(spec) => spec,
        Err(error) => {
            let notice = error.to_string();
            return Paragraph::new(notice);
        }
    };
    let body = if spec.highlight {
        let margin = spec.horizontal.saturating_mul(2);
        let width = area.width.saturating_sub(margin);
        let available = usize::from(width);
        let lines = match extensions::markdown(renderer, spec.body, colors, available) {
            Ok(lines) => lines,
            Err(error) => {
                let notice = error.to_string();
                return Paragraph::new(notice);
            }
        };
        Paragraph::new(lines)
    } else {
        Paragraph::new(spec.body)
    };
    let surface = surface(area, spec.horizontal, spec.vertical);
    if spec.panel {
        let panel = surface.bg(colors.panel);
        body.fg(colors.text).bg(colors.panel).block(panel)
    } else {
        body.block(surface)
    }
}

fn widget<'source>(
    row: &'source Row,
    colors: &Palette,
    area: Rect,
    renderer: &mut Renderer,
) -> Paragraph<'source> {
    let body = match row {
        Row::Notice(value) => {
            let text = value.trim_end_matches('\n');
            Paragraph::new(text)
        }
        Row::User(value) => {
            let panel = surface(area, 2, 1).bg(colors.code);
            let content = value.as_str();
            Paragraph::new(content)
                .fg(colors.text)
                .bg(colors.code)
                .block(panel)
        }
        Row::Assistant(value) => response(value, colors, area, renderer),
    };
    body.wrap(Wrap { trim: false })
}

pub fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    view: &mut Transcript,
    colors: &Palette,
    renderer: &mut Renderer,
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
    let scroll = &mut view.scroll;
    scroll.page = page;
    let reading = scroll.position.is_some() || scroll.up > 0;
    let limit = if reading { view.rows.len() } else { page };
    let rows = view
        .rows
        .iter()
        .rev()
        .take(limit)
        .map(|row| match row {
            Row::Assistant(message) => {
                let args = [message.as_str(), width.as_str()];
                let value = extensions::text(renderer, &args);
                let response_row = Row::Assistant(value);
                Cow::Owned(response_row)
            }
            Row::User(_) | Row::Notice(_) => Cow::Borrowed(row),
        })
        .collect::<Vec<_>>();
    let mut blocks = Vec::new();
    let mut total = 0_usize;
    let mut previous = false;
    for item in rows.iter().rev() {
        let row = item.as_ref();
        let panel = !matches!(row, Row::Notice(_));
        if panel && previous {
            total += usize::from(spacing.conversation);
        }
        previous = panel;
        let block = widget(row, colors, area, renderer);
        let count = block.line_count(area.width);
        blocks.push((total, count, block));
        total += count;
    }
    let bottom = total.saturating_sub(page);
    let position = match scroll.position {
        Some(top) => top.min(bottom),
        None => bottom,
    };
    let top = position.saturating_sub(scroll.up);
    scroll.up = 0;
    scroll.position = (top < bottom).then_some(top);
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
