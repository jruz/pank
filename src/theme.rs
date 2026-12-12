use crate::{
    extensions::Renderer,
    highlight,
    transcript::{Row, Transcript},
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Stylize as _},
    widgets::{Block, Padding, Paragraph, Wrap},
};
use std::borrow::Cow;

pub struct Layout<'source> {
    body: &'source str,
    highlight: bool,
    horizontal: u16,
    panel: bool,
    vertical: u16,
}

pub struct Palette {
    pub accent: Color,
    pub border: Color,
    pub code: Color,
    pub keyword: Color,
    pub muted: Color,
    pub number: Color,
    pub panel: Color,
    pub string: Color,
    pub text: Color,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid theme color: {0}")]
    Color(#[from] ratatui::style::ParseColorError),
    #[error("theme must return nine colors, received {0}")]
    Count(usize),
    #[error("Invalid response layout")]
    Layout,
    #[error(transparent)]
    Padding(#[from] std::num::ParseIntError),
}

pub fn parse(value: &str) -> Result<Palette, Error> {
    let colors = value
        .split_whitespace()
        .map(str::parse::<Color>)
        .collect::<Result<Vec<_>, _>>()?;
    let [
        border,
        panel,
        text,
        code,
        accent,
        keyword,
        string,
        number,
        muted,
    ] = colors.try_into().map_err(|values: Vec<Color>| {
        let count = values.len();
        Error::Count(count)
    })?;
    Ok(Palette {
        accent,
        border,
        code,
        keyword,
        muted,
        number,
        panel,
        string,
        text,
    })
}

pub fn layout(value: &str) -> Result<Layout<'_>, Error> {
    let (header, body) = value.split_once('\n').ok_or(Error::Layout)?;
    let fields = header.split_whitespace().collect::<Vec<_>>();
    let [surface, x, y, format] = fields.as_slice() else {
        return Err(Error::Layout);
    };
    let panel = match *surface {
        "panel" => true,
        "transparent" => false,
        _ => return Err(Error::Layout),
    };
    let highlight = match *format {
        "highlight" => true,
        "plain" => false,
        _ => return Err(Error::Layout),
    };
    let horizontal = x.parse::<u16>()?;
    let vertical = y.parse::<u16>()?;
    Ok(Layout {
        body,
        highlight,
        horizontal,
        panel,
        vertical,
    })
}

fn response<'source>(value: &'source str, colors: &Palette, area: Rect) -> Paragraph<'source> {
    let spec = match layout(value) {
        Ok(spec) => spec,
        Err(error) => {
            let notice = error.to_string();
            return Paragraph::new(notice);
        }
    };
    let body = if spec.highlight {
        let lines = highlight::reply(spec.body, colors);
        Paragraph::new(lines)
    } else {
        Paragraph::new(spec.body)
    };
    let max_x = area.width.saturating_sub(1).midpoint(0);
    let x = spec.horizontal.min(max_x);
    let max_y = area.height.saturating_sub(1).midpoint(0);
    let y = spec.vertical.min(max_y);
    let padding = Padding::symmetric(x, y);
    let surface = Block::default().padding(padding);
    if spec.panel {
        let panel = surface.bg(colors.panel);
        body.fg(colors.text).bg(colors.panel).block(panel)
    } else {
        body.block(surface)
    }
}

fn widget<'source>(row: &'source Row, colors: &Palette, area: Rect) -> Paragraph<'source> {
    let body = match row {
        Row::Notice(value) => {
            let text = value.trim_end_matches('\n');
            Paragraph::new(text)
        }
        Row::User(value) => Paragraph::new(format!("You: {value}")).fg(colors.accent),
        Row::Tool(value) => Paragraph::new(format!("[{value}]"))
            .fg(colors.muted)
            .bg(colors.code),
        Row::Assistant(value) => response(value, colors, area),
    };
    body.wrap(Wrap { trim: false })
}

pub fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    view: &Transcript,
    colors: &Palette,
    renderer: &mut Renderer,
) {
    if area.width == 0 {
        return;
    }
    let width = area.width.to_string();
    let limit = usize::from(area.height);
    let rows = view
        .rows
        .iter()
        .rev()
        .filter(|row| !view.hidden || !matches!(row, Row::Tool(_)))
        .take(limit)
        .map(|row| match row {
            Row::Assistant(message) => {
                let args = [message.as_str(), width.as_str()];
                let value = renderer.text(&args);
                let response_row = Row::Assistant(value);
                Cow::Owned(response_row)
            }
            Row::User(_) | Row::Notice(_) | Row::Tool(_) => Cow::Borrowed(row),
        })
        .collect::<Vec<_>>();
    let mut left = area.height;
    let mut visible = Vec::new();
    for item in &rows {
        if left == 0 {
            break;
        }
        let row = item.as_ref();
        let block = widget(row, colors, area);
        let count = block.line_count(area.width);
        let Ok(total) = u16::try_from(count) else {
            let notice = Paragraph::new("Message exceeds terminal scroll limit");
            visible.push((notice, 1));
            break;
        };
        let height = total.min(left);
        let offset = total - height;
        visible.push((block.scroll((offset, 0)), height));
        left -= height;
    }
    let mut y = area.y;
    for (block, height) in visible.into_iter().rev() {
        let rect = Rect::new(area.x, y, area.width, height);
        frame.render_widget(block, rect);
        y += height;
    }
}
