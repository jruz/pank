use pank_gleam::contracts::theme::{Attribute, Theme};
use ratatui::style::{Color, Style};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Palette {
    pub accent: Color,
    pub assistant: Style,
    pub border: Style,
    pub code: Color,
    pub input: Style,
    pub modal: Modal,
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
pub struct Modal {
    pub action: Style,
    pub active: Style,
    pub backdrop: Style,
    pub border: Style,
    pub key: Style,
    pub selected: Style,
    pub surface: Style,
    pub tab: Style,
    pub title: Style,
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
    #[error("missing theme key: {0}")]
    Missing(String),
}

type Colors<'source> = BTreeMap<&'source str, Color>;

fn color(colors: &Colors<'_>, name: &str) -> Result<Color, Error> {
    if let Some(value) = colors.get(name) {
        return Ok(*value);
    }
    let value = name.parse()?;
    Ok(value)
}

fn decoration(colors: &Colors<'_>, spec: &[Attribute]) -> Result<Style, Error> {
    let mut style = Style::new();
    for attr in spec {
        style = match attr {
            Attribute::Bold => style.bold(),
            Attribute::Italic => style.italic(),
            Attribute::Strike => style.crossed_out(),
            Attribute::Underline => style.underlined(),
            Attribute::Foreground(name) => {
                let color = color(colors, name)?;
                style.fg(color)
            }
            Attribute::Background(name) => {
                let color = color(colors, name)?;
                style.bg(color)
            }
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

pub fn parse(value: &Theme) -> Result<Palette, Error> {
    let mut colors = Colors::new();
    for (name, code) in &value.colors {
        let color = code.parse()?;
        colors.insert(name, color);
    }
    let styles = value
        .targets
        .iter()
        .map(|(name, spec)| {
            let style = decoration(&colors, spec)?;
            Ok((name.clone(), style))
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
        modal: Modal {
            action: get("modal.action")?,
            backdrop: get("modal.backdrop")?,
            border: get("modal.border")?,
            key: get("modal.key")?,
            selected: get("modal.selected")?,
            surface: get("modal.surface")?,
            tab: get("modal.tab")?,
            active: get("modal.tab.active")?,
            title: get("modal.title")?,
        },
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
