use crate::theme;
use ratatui::{
    style::{Color, Style},
    text,
};

pub fn styled(source: &str, colors: &theme::Palette) -> text::Text<'static> {
    let mut result = text::Text::default();
    for row in source.lines() {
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
        result.push_line(line);
    }
    result
}
