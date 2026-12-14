use crate::{highlight, theme::Palette};
use ratatui::{
    style::Style,
    text::{Line, Span},
};
use serde_json::Value;
use steel::{
    rvals::SteelVal,
    steel_vm::{engine::Engine, register_fn::RegisterFn as _},
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Invalid UI action: {0}")]
    Action(String),
    #[error(transparent)]
    Dimension(#[from] std::num::TryFromIntError),
    #[error("Expected a UI action or text")]
    Shape,
}

fn string(value: &str) -> SteelVal {
    let owned = value.to_owned();
    let text = owned.into();
    SteelVal::StringV(text)
}

fn list(items: impl Iterator<Item = SteelVal>) -> SteelVal {
    let values = items.collect();
    SteelVal::ListV(values)
}

pub fn data(value: &Value) -> SteelVal {
    match value {
        Value::String(text) => string(text),
        Value::Bool(flag) => SteelVal::BoolV(*flag),
        Value::Number(number) => {
            let digits = number.to_string();
            string(&digits)
        }
        Value::Null => SteelVal::BoolV(false),
        Value::Array(values) => {
            let items = values.iter().map(data);
            list(items)
        }
        Value::Object(fields) => {
            let pairs = fields.iter().map(|(key, item)| {
                let pair = [string(key), data(item)].into_iter();
                list(pair)
            });
            list(pairs)
        }
    }
}

fn markdown(source: &str) -> SteelVal {
    let mut language = None;
    let mut nodes = Vec::new();
    let mut rows = source.lines().peekable();
    while let Some(row) = rows.next() {
        let trimmed = row.trim_start();
        let mut fields = Vec::new();
        if language.is_none()
            && row.contains('|')
            && rows.peek().is_some_and(|next| highlight::separator(next))
        {
            rows.next();
            let cells = |line: &str| {
                let parts = highlight::cells(line).map(string);
                list(parts)
            };
            let mut grid = vec![cells(row)];
            while let Some(next) =
                rows.next_if(|next| next.contains('|') && !next.trim().starts_with("```"))
            {
                let record = cells(next);
                grid.push(record);
            }
            let items = grid.into_iter();
            fields.extend([string("table"), list(items)]);
        } else if let Some(tag) = trimmed.strip_prefix("```")
            && language.is_none()
        {
            let name = tag.trim().to_ascii_lowercase();
            fields.extend([string("open"), string(tag)]);
            language = Some(name);
        } else if trimmed.trim_end() == "```" {
            language = None;
            fields.extend([string("close"), string("")]);
        } else if let Some(name) = &language {
            fields.extend([string("code"), string(row), string(name)]);
        } else if let Some(title) = trimmed.trim_start_matches('#').strip_prefix(' ') {
            fields.extend([string("heading"), string(title)]);
        } else if let Some(quote) = trimmed.strip_prefix("> ") {
            fields.extend([string("quote"), string(quote)]);
        } else if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            let (indent, _) = row.split_at(row.len() - trimmed.len());
            fields.extend([string("item"), string(item), string(indent)]);
        } else {
            fields.extend([string("text"), string(row)]);
        }
        let children = fields.into_iter();
        let node = list(children);
        nodes.push(node);
    }
    let items = nodes.into_iter();
    list(items)
}

fn inline(mut rest: &str) -> SteelVal {
    let mut nodes = Vec::new();
    while let Some(index) = rest.find(['`', '*', '~', '[']) {
        let (before, suffix) = rest.split_at(index);
        if !before.is_empty() {
            nodes.push(vec!["text", before]);
        }
        if let Some(link) = suffix.strip_prefix('[')
            && let Some((label, target)) = link.split_once("](")
            && !label.contains(['[', ']'])
            && let Some((url, tail)) = target.split_once(')')
        {
            nodes.push(vec!["link", label, url]);
            rest = tail;
            continue;
        }
        if let Some(marker) = ["**", "~~", "`", "*"]
            .into_iter()
            .find(|token| suffix.starts_with(token))
            && let Some(body) = suffix.strip_prefix(marker)
            && let Some((value, tail)) = body.split_once(marker)
        {
            nodes.push(vec![marker, value]);
            rest = tail;
            continue;
        }
        let (literal, tail) = suffix.split_at(1);
        nodes.push(vec!["text", literal]);
        rest = tail;
    }
    nodes.push(vec!["text", rest]);
    let values = nodes.into_iter().map(|node| {
        let fields = node.into_iter().map(string);
        list(fields)
    });
    list(values)
}
pub fn overlay(
    frame: &mut ratatui::Frame<'_>,
    lines: Vec<Line<'_>>,
    offset: &mut u16,
    title: &str,
    help: &str,
    spacing: &str,
) {
    use ratatui::{
        layout::Margin,
        widgets::{Block, Clear, Paragraph, Wrap},
    };
    let mut values = spacing.split_whitespace().map(str::parse::<u16>);
    let (Some(Ok(horizontal)), Some(Ok(vertical))) = (values.next(), values.next()) else {
        return;
    };
    let margin = Margin {
        horizontal,
        vertical,
    };
    let canvas = frame.area();
    let area = canvas.inner(margin);
    let border = Block::bordered().title(title).title_bottom(help);
    let pane = Paragraph::new(lines)
        .block(border)
        .wrap(Wrap { trim: false });
    let count = pane.line_count(area.width);
    let height = usize::from(area.height);
    let last = count.saturating_sub(height);
    if let Ok(limit) = u16::try_from(last) {
        *offset = (*offset).min(limit);
    } else {
        tracing::debug!(last, "scroll range exceeds u16");
    }
    let visible = pane.scroll((*offset, 0));
    frame.render_widget(Clear, canvas);
    frame.render_widget(visible, area);
}

pub fn register(engine: &mut Engine) {
    engine.register_fn("ui-trim", |text: String| text.trim().to_owned());
    engine.register_fn("ui-inline", |source: String| inline(&source));
    engine.register_fn("ui-split", |source: String, delimiter: String| {
        let pieces = source.split(&delimiter).map(string);
        list(pieces)
    });
    engine.register_fn("ui-prefix", |source: String, prefix: String| {
        source.starts_with(&prefix)
    });
    engine.register_fn("ui-json", |source: String| {
        match serde_json::from_str::<Value>(&source) {
            Ok(value) => data(&value),
            Err(error) => {
                tracing::debug!(%error);
                SteelVal::BoolV(false)
            }
        }
    });
    engine.register_fn("ui-markdown-nodes", |source: String| markdown(&source));
}

fn style(role: &str, colors: &Palette) -> Result<Style, Error> {
    let base = Style::default();
    let value = match role {
        "number" => base.fg(colors.number),
        "error" => base.fg(colors.number).bold(),
        "string" => base.fg(colors.string),
        "accent" => base.fg(colors.accent),
        "muted" => base.fg(colors.muted),
        "bold" => base.bold(),
        "italic" => base.italic(),
        "underline" => base.underlined(),
        "strike" => base.crossed_out(),
        "code" => base.bg(colors.code),
        "panel" => base.bg(colors.panel),
        "text" => base.fg(colors.text),
        _ => {
            let name = role.to_owned();
            let error = Error::Action(name);
            return Err(error);
        }
    };
    Ok(value)
}

fn text(value: &SteelVal) -> Result<&str, Error> {
    let SteelVal::StringV(value) = value else {
        return Err(Error::Shape);
    };
    let result = value.as_str();
    Ok(result)
}

fn owned(line: Line<'_>) -> Line<'static> {
    let mut output = Line::default();
    for span in line.spans {
        let token = span.content.into_owned();
        let styled = Span::styled(token, span.style);
        output.push_span(styled);
    }
    output.style = line.style;
    output
}

fn append(target: &mut Line<'static>, line: Line<'static>) {
    for mut span in line.spans {
        span.style = line.style.patch(span.style);
        target.push_span(span);
    }
}

fn grid_rows(
    rows: &SteelVal,
    colors: &Palette,
    width: usize,
) -> Result<Vec<Vec<Line<'static>>>, Error> {
    let SteelVal::ListV(rows) = rows else {
        return Err(Error::Shape);
    };
    let mut grid = Vec::new();
    for row in rows.iter() {
        let SteelVal::ListV(cells) = row else {
            return Err(Error::Shape);
        };
        let mut columns = Vec::new();
        for cell in cells.iter() {
            let pieces = draw(cell, colors, width)?;
            columns.extend(pieces);
        }
        grid.push(columns);
    }
    Ok(grid)
}

pub fn draw(value: &SteelVal, colors: &Palette, width: usize) -> Result<Vec<Line<'static>>, Error> {
    if let SteelVal::StringV(content) = value {
        let rows = content
            .as_str()
            .split('\n')
            .map(|row| {
                let copy = row.to_owned();
                Line::from(copy)
            })
            .collect();
        return Ok(rows);
    }
    let SteelVal::ListV(node) = value else {
        return Err(Error::Shape);
    };
    let mut parts = node.iter();
    let head = parts.next().ok_or(Error::Shape)?;
    let action = text(head)?;
    let args = parts.collect::<Vec<_>>();
    let mut lines = Vec::new();
    match (action, args.as_slice()) {
        ("column", children) => {
            for child in children {
                let block = draw(child, colors, width)?;
                lines.extend(block);
            }
        }
        ("row", children) => {
            let mut line = Line::default();
            for child in children {
                let mut block = draw(child, colors, width)?;
                if block.len() != 1 {
                    return Err(Error::Shape);
                }
                let piece = block.pop().ok_or(Error::Shape)?;
                append(&mut line, piece);
            }
            lines.push(line);
        }
        ("style", [role, child]) => {
            let name = text(role)?;
            let decoration = style(name, colors)?;
            lines = draw(child, colors, width)?;
            for line in &mut lines {
                line.style = line.style.patch(decoration);
            }
        }
        ("divider", [symbol]) => {
            let glyph = text(symbol)?;
            if unicode_width::UnicodeWidthStr::width(glyph) != 1 {
                return Err(Error::Shape);
            }
            let rule = glyph.repeat(width);
            let line = Line::from(rule);
            lines.push(line);
        }
        ("fill", [child]) => {
            let rows = draw(child, colors, width)?;
            for line in rows {
                highlight::fill(&mut lines, line, width);
            }
        }
        ("grid", [SteelVal::IntV(minimum), bar, rule, cross, end, rows]) => {
            let grid = grid_rows(rows, colors, width)?;
            let markers = [text(bar)?, text(rule)?, text(cross)?, text(end)?];
            let minimum = usize::try_from(*minimum)?;
            lines = highlight::table(grid, colors, width, minimum, markers);
        }
        ("highlight", [name, source]) => {
            let language = text(name)?;
            let code = text(source)?;
            for row in code.split('\n') {
                let highlighted = highlight::syntax(row, language, colors);
                let line = owned(highlighted);
                lines.push(line);
            }
        }
        _ => {
            let name = action.to_owned();
            let error = Error::Action(name);
            return Err(error);
        }
    }
    Ok(lines)
}
