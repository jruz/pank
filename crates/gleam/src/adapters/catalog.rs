use super::{cache, chat, commands, context, input, interface, layout, panel, theme};
use crate::domain;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
pub(crate) enum Surface {
    Activity,
    Cache,
    Conversation,
    Context,
    Help,
    Input(Box<input::Facts>),
    Interface,
    Layout,
    Log,
    Messages,
    Panel,
    Status,
    Theme,
    Tools,
}

#[derive(Serialize, Deserialize)]
pub enum Preview {
    Activity(chat::ActivityOutput),
    Cache(cache::NextContext),
    Conversation(Vec<String>, chat::ConversationOutput),
    Context(context::Panel),
    Help(commands::HelpView),
    Input(Vec<String>, Box<input::View>),
    Interface(Box<interface::Interface>),
    Layout(layout::Size, layout::Layout),
    Log {
        heading: super::modal::Modal,
        text: String,
    },
    Messages(Vec<chat::MessageRow>),
    Notice(String),
    Panel(panel::Rows),
    Status(domain::Rows),
    Theme(theme::Theme),
    Tools(chat::ToolsOutput),
}

pub type Catalog = BTreeMap<String, Preview>;
