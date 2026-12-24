use steel::rvals;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("layout.scm: conversation requires fill height")]
    ConversationHeight,
    #[error(transparent)]
    Dimension(#[from] std::num::TryFromIntError),
    #[error("layout.scm: expected exactly one visible fill block")]
    Fill,
    #[error("layout.scm: invalid or repeated block name: {0}")]
    Name(String),
    #[error(
        "layout.scm: expected blocks with a name, fill/auto/row-limit height, gap and visibility"
    )]
    Shape,
}

#[derive(Clone, Copy)]
pub enum Height {
    Auto,
    Fill,
    Limit(std::num::NonZeroU16),
}

#[derive(Clone, Copy)]
pub enum Component {
    Activityline,
    Custom,
    Input,
    Messages,
    Statusline,
}

#[derive(Clone, Copy)]
pub enum Body {
    Conversation,
    Sized(Component, Height),
}

pub struct Block {
    pub body: Body,
    pub gap: u16,
    pub name: String,
    pub visible: bool,
}

#[must_use]
pub const fn fills(body: Body) -> bool {
    matches!(body, Body::Conversation | Body::Sized(_, Height::Fill))
}

fn height(value: &rvals::SteelVal) -> Result<Height, Error> {
    if let rvals::SteelVal::IntV(rows) = value {
        let rows = u16::try_from(*rows)?;
        let limit = std::num::NonZeroU16::try_from(rows)?;
        let height = Height::Limit(limit);
        return Ok(height);
    }
    let rvals::SteelVal::StringV(name) = value else {
        return Err(Error::Shape);
    };
    match name.as_str() {
        "auto" => Ok(Height::Auto),
        "fill" => Ok(Height::Fill),
        _ => Err(Error::Shape),
    }
}

fn body(name: &str, height: Height) -> Result<Body, Error> {
    let component = match name {
        "conversation" if matches!(height, Height::Fill) => return Ok(Body::Conversation),
        "conversation" => return Err(Error::ConversationHeight),
        "activityline" => Component::Activityline,
        "input" => Component::Input,
        "messages" => Component::Messages,
        "statusline" => Component::Statusline,
        _ => Component::Custom,
    };
    let body = Body::Sized(component, height);
    Ok(body)
}

pub fn parse(value: &rvals::SteelVal) -> Result<Vec<Block>, Error> {
    let rvals::SteelVal::ListV(values) = value else {
        return Err(Error::Shape);
    };
    let mut blocks: Vec<Block> = Vec::new();
    for item in values.iter() {
        let rvals::SteelVal::ListV(fields) = item else {
            return Err(Error::Shape);
        };
        let fields = fields.iter().collect::<Vec<_>>();
        let [
            rvals::SteelVal::StringV(name),
            size,
            rvals::SteelVal::IntV(gap),
            rvals::SteelVal::BoolV(visible),
        ] = fields.as_slice()
        else {
            return Err(Error::Shape);
        };
        if name.is_empty()
            || !name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
            || blocks.iter().any(|block| block.name == name.as_str())
        {
            let invalid = name.to_string();
            let error = Error::Name(invalid);
            return Err(error);
        }
        let height = height(size)?;
        blocks.push(Block {
            body: body(name, height)?,
            gap: u16::try_from(*gap)?,
            name: name.to_string(),
            visible: *visible,
        });
    }
    let fills = blocks
        .iter()
        .filter(|block| block.visible && fills(block.body))
        .count();
    if fills != 1 {
        return Err(Error::Fill);
    }
    Ok(blocks)
}
