use ratatui::style::Color;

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
    pub border: Color,
    pub code: Color,
    pub keyword: Color,
    pub message: Color,
    pub muted: Color,
    pub number: Color,
    pub panel: Color,
    pub string: Color,
    pub text: Color,
    pub warning: Color,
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
    #[error("Invalid response layout")]
    Layout,
    #[error(transparent)]
    Padding(#[from] std::num::ParseIntError),
}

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
        message,
        warning,
    ] = colors.try_into().map_err(|values: Vec<Color>| {
        let count = values.len();
        Error::Count(count)
    })?;
    Ok(Palette {
        accent,
        border,
        code,
        keyword,
        message,
        muted,
        number,
        panel,
        string,
        text,
        warning,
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
