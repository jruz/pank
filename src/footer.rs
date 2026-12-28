use crate::theme;
use ratatui::{
    style::{Color, Style},
    text,
};

fn parse(row: &str, colors: &theme::Palette) -> text::Line<'static> {
    let mut line = text::Line::default();
    let mut rest = row;
    let mut color = Style::new();
    while let Some((before, after)) = rest.split_once("[[") {
        let Some((tag, tail)) = after.split_once("]]") else {
            break;
        };
        let next = if let Some(style) = theme::named(colors, tag) {
            style
        } else {
            match tag.parse::<Color>() {
                Ok(value) => Style::new().fg(value),
                Err(error) => {
                    tracing::warn!(%error);
                    break;
                }
            }
        };
        let value = before.to_owned();
        let span = text::Span::styled(value, color);
        line.push_span(span);
        color = next;
        rest = tail;
    }
    let value = rest.to_owned();
    let span = text::Span::styled(value, color);
    line.push_span(span);
    line
}

fn fit(line: text::Line<'static>, width: usize, overflow: String) -> text::Line<'static> {
    use crate::capabilities::render;
    if line.width() <= width {
        return line;
    }
    let suffix = render::take_columns(overflow, width);
    let suffix = text::Span::raw(suffix);
    let reserved = suffix.width();
    let mut space = width.saturating_sub(reserved);
    let mut fitted = text::Line::default();
    for span in line.spans {
        if span.width() > space {
            let content = span.content.into_owned();
            let prefix = render::take_columns(content, space);
            let clipped = text::Span::styled(prefix, span.style);
            fitted.push_span(clipped);
            break;
        }
        space -= span.width();
        fitted.push_span(span);
    }
    fitted.push_span(suffix);
    fitted
}

pub fn styled(
    rows: pank_gleam::domain::Rows,
    colors: &theme::Palette,
    width: u16,
) -> text::Text<'static> {
    let mut result = text::Text::default();
    for row in rows {
        let mut line = text::Line::default();
        let mut remaining = usize::from(width);
        for cell in row {
            if remaining == 0 {
                break;
            }
            let columns = cell.width.map_or(remaining, usize::from).min(remaining);
            let body = parse(&cell.text, colors);
            let fitted = fit(body, columns, cell.overflow);
            let used = fitted.width();
            let padding = columns.saturating_sub(used);
            line.spans.extend(fitted.spans);
            if cell.width.is_some() {
                let spaces = " ".repeat(padding);
                line.push_span(spaces);
            }
            remaining -= columns;
        }
        result.push_line(line);
    }
    result
}
