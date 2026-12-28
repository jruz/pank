use ratatui::style::{Color, Style};
use std::{collections::BTreeMap, sync::Arc};

pub struct Layout<'source> {
    pub body: &'source str,
    pub highlight: bool,
    pub horizontal: u16,
    pub panel: bool,
    pub vertical: u16,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Palette {
    pub accent: Color,
    pub assistant: Style,
    pub border: Style,
    pub code: Color,
    pub input: Style,
    pub muted: Color,
    pub number: Color,
    pub panel: Color,
    pub string: Color,
    pub syntax: Syntax,
    pub table_border: Style,
    pub table_header: Style,
    pub targets: Arc<BTreeMap<String, Style>>,
    pub text: Color,
    pub user: Style,
    pub warning: Color,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Syntax {
    pub comment: Style,
    pub function: Style,
    pub keyword: Style,
    pub number: Style,
    pub operator: Style,
    pub property: Style,
    pub punctuation: Style,
    pub string: Style,
    pub type_name: Style,
    pub variable: Style,
}

pub struct Spacing {
    pub conversation: u16,
    pub input: u16,
    pub margin: u16,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid theme color: {0}")]
    Color(#[from] ratatui::style::ParseColorError),
    #[error("theme must return eleven colors, received {0}")]
    Count(usize),
    #[error("invalid theme declaration: {0}")]
    Declaration(String),
    #[error("Invalid response layout")]
    Layout,
    #[error("missing theme key: {0}")]
    Missing(String),
    #[error(transparent)]
    Padding(#[from] std::num::ParseIntError),
}

type Colors<'source> = BTreeMap<&'source str, Color>;

pub fn spacing(value: &str) -> Result<Spacing, Error> {
    let fields = value.split_whitespace().collect::<Vec<_>>();
    let [conversation, input, margin] = fields.as_slice() else {
        return Err(Error::Layout);
    };
    let conversation = conversation.parse::<u8>()?;
    let input = input.parse::<u8>()?;
    let margin = margin.parse::<u8>()?;
    Ok(Spacing {
        conversation: u16::from(conversation),
        input: u16::from(input),
        margin: u16::from(margin),
    })
}

fn legacy(colors: &mut Colors<'_>, line: &str) -> Result<(), Error> {
    let keys = [
        "border", "panel", "text", "code", "accent", "keyword", "string", "number", "muted",
        "message", "warning",
    ];
    let values = line.split_whitespace().collect::<Vec<_>>();
    let count = values.len();
    if count != keys.len() {
        let error = Error::Count(count);
        return Err(error);
    }
    for (key, value) in keys.into_iter().zip(values) {
        let color = value.parse()?;
        colors.insert(key, color);
    }
    Ok(())
}

fn color(colors: &Colors<'_>, name: &str) -> Result<Color, Error> {
    if let Some(value) = colors.get(name) {
        return Ok(*value);
    }
    let value = name.parse()?;
    Ok(value)
}

fn decoration(colors: &Colors<'_>, spec: &str) -> Result<Style, Error> {
    let mut style = Style::new();
    for part in spec.split_whitespace() {
        style = match part {
            "bold" => style.bold(),
            "italic" => style.italic(),
            "underline" => style.underlined(),
            "strike" => style.crossed_out(),
            _ => match part.split_once(':') {
                Some(("fg", name)) => {
                    let color = color(colors, name)?;
                    style.fg(color)
                }
                Some(("bg", name)) => {
                    let color = color(colors, name)?;
                    style.bg(color)
                }
                _ => {
                    let part = part.to_owned();
                    let error = Error::Declaration(part);
                    return Err(error);
                }
            },
        };
    }
    Ok(style)
}

fn required<V>(
    values: &BTreeMap<impl std::borrow::Borrow<str> + Ord, V>,
    key: &str,
) -> Result<V, Error>
where
    V: Copy,
{
    values.get(key).copied().ok_or_else(|| {
        let key = key.to_owned();
        Error::Missing(key)
    })
}

pub fn named(colors: &Palette, name: &str) -> Option<Style> {
    colors.targets.get(name).copied()
}

pub fn parse(value: &str) -> Result<Palette, Error> {
    let mut colors = Colors::new();
    let mut targets = BTreeMap::new();
    for (index, line) in value.lines().enumerate() {
        let mut fields = line.splitn(3, ' ');
        match (fields.next(), fields.next(), fields.next()) {
            (Some("color"), Some(name), Some(code)) => {
                let color = code.parse()?;
                colors.insert(name, color);
            }
            (Some("target"), Some(name), Some(spec)) if !name.is_empty() => {
                let name = name.to_owned();
                targets.insert(name, spec);
            }
            _ if index == 0 => legacy(&mut colors, line)?,
            _ => {
                let line = line.to_owned();
                let error = Error::Declaration(line);
                return Err(error);
            }
        }
    }
    let styles = targets
        .into_iter()
        .map(|(name, spec)| {
            let style = decoration(&colors, spec)?;
            Ok((name, style))
        })
        .collect::<Result<BTreeMap<_, _>, Error>>()?;
    palette(&colors, styles)
}

fn palette(colors: &Colors<'_>, styles: BTreeMap<String, Style>) -> Result<Palette, Error> {
    let get = |key| required(&styles, key);
    let user = get("chat.user.background")?;
    let user_text = get("chat.user.text")?;
    let user = user.patch(user_text);
    let assistant = get("chat.agent.background")?;
    let assistant_text = get("chat.agent.text")?;
    let assistant = assistant.patch(assistant_text);
    let syntax = Syntax {
        comment: get("syntax.comment")?,
        function: get("syntax.function")?,
        keyword: get("syntax.keyword")?,
        number: get("syntax.number")?,
        operator: get("syntax.operator")?,
        property: get("syntax.property")?,
        punctuation: get("syntax.punctuation")?,
        string: get("syntax.string")?,
        type_name: get("syntax.type")?,
        variable: get("syntax.variable")?,
    };
    Ok(Palette {
        accent: required(colors, "accent")?,
        border: get("input.border")?,
        input: get("input.text")?,
        code: required(colors, "code")?,
        muted: required(colors, "muted")?,
        number: required(colors, "number")?,
        panel: required(colors, "panel")?,
        string: required(colors, "string")?,
        table_border: get("chat.table.border")?,
        table_header: get("chat.table.header")?,
        text: required(colors, "text")?,
        warning: required(colors, "warning")?,
        assistant,
        user,
        syntax,
        targets: Arc::new(styles),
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
