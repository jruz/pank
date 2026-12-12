use crate::{
    extensions::{self, Renderer},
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

pub struct Spacing {
    pub activity: u16,
    pub conversation: u16,
    pub input: u16,
    pub margin: u16,
    pub queue_above: bool,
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

pub fn spacing(value: &str) -> Result<Spacing, Error> {
    let fields = value.split_whitespace().collect::<Vec<_>>();
    let [conversation, activity, input, margin, order] = fields.as_slice() else {
        return Err(Error::Layout);
    };
    let queue_above = match *order {
        "above" => true,
        "below" => false,
        _ => return Err(Error::Layout),
    };
    let activity = activity.parse::<u8>()?;
    let conversation = conversation.parse::<u8>()?;
    let input = input.parse::<u8>()?;
    let margin = margin.parse::<u8>()?;
    Ok(Spacing {
        activity: u16::from(activity),
        conversation: u16::from(conversation),
        input: u16::from(input),
        margin: u16::from(margin),
        queue_above,
    })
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

fn surface(area: Rect, horizontal: u16, vertical: u16) -> Block<'static> {
    let max_x = area.width.saturating_sub(1).midpoint(0);
    let max_y = area.height.saturating_sub(1).midpoint(0);
    let x = horizontal.min(max_x);
    let y = vertical.min(max_y);
    let padding = Padding::symmetric(x, y);
    Block::default().padding(padding)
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
    let surface = surface(area, spec.horizontal, spec.vertical);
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
        Row::User(value) => {
            let panel = surface(area, 2, 1).bg(colors.code);
            let content = value.as_str();
            Paragraph::new(content)
                .fg(colors.text)
                .bg(colors.code)
                .block(panel)
        }
        Row::Assistant(value) => response(value, colors, area),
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
        let block = widget(row, colors, area);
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
