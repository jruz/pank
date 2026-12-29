use pank_gleam::contracts::layout;
use pank_gleam::contracts::layout::Height;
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

pub fn prepare(spec: layout::Block) -> Block {
    let body = match spec.name.as_str() {
        "conversation" => Body::Conversation,
        "activityline" => Body::Sized(Component::Activityline, spec.height),
        "messages" => Body::Sized(Component::Messages, spec.height),
        "input" => Body::Sized(Component::Input, spec.height),
        "statusline" => Body::Sized(Component::Statusline, spec.height),
        _ => Body::Sized(Component::Custom, spec.height),
    };
    Block {
        body,
        name: spec.name,
        gap: spec.gap,
        visible: spec.visible,
    }
}
