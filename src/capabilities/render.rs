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
    let mut fenced = false;
    let nodes = source.lines().map(|row| {
        let trimmed = row.trim_start();
        let (kind, body) = if let Some(tag) = trimmed.strip_prefix("```") {
            fenced = !fenced;
            (if fenced { "open" } else { "close" }, tag)
        } else if fenced {
            ("code", row)
        } else if let Some(title) = trimmed.trim_start_matches('#').strip_prefix(' ') {
            ("heading", title)
        } else if let Some(quote) = trimmed.strip_prefix("> ") {
            ("quote", quote)
        } else if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            ("item", item)
        } else if trimmed.contains('|') {
            ("table-row", row)
        } else {
            ("text", row)
        };
        let pair = [string(kind), string(body)].into_iter();
        list(pair)
    });
    list(nodes)
}

pub fn register(engine: &mut Engine) {
    engine.register_fn("ui-markdown-nodes", |source: String| markdown(&source));
}

fn style(role: &str, colors: &Palette) -> Result<Style, Error> {
    let base = Style::default();
    let value = match role {
        "accent" => base.fg(colors.accent),
        "muted" => base.fg(colors.muted),
        "bold" => base.bold(),
        "italic" => base.italic(),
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
        ("highlight", [name, source]) => {
            let language = text(name)?;
            let code = text(source)?;
            for row in code.lines() {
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
