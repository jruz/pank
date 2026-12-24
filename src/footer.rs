use ratatui::{style::Color, text};

pub fn styled(source: &str) -> text::Text<'static> {
    let mut result = text::Text::default();
    for row in source.lines() {
        let mut line = text::Line::default();
        let mut rest = row;
        let mut color = Color::default();
        while let Some((before, after)) = rest.split_once("[[") {
            let Some((tag, tail)) = after.split_once("]]") else {
                break;
            };
            let next = match tag.parse::<Color>() {
                Ok(value) => value,
                Err(error) => {
                    tracing::warn!(%error);
                    break;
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
