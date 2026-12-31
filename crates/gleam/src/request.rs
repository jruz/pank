use crate::adapters::{
    account, accounts, cache, catalog, chat, commands, config, context, input, instructions,
    interface, layout, lifecycle, listener, panel, provider, sources, status, stop, tools,
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub(crate) enum Request {
    Scenarios(catalog::Surface),
    Cache(Option<cache::Timing>),
    Chat(Box<chat::Input>),
    Context(Box<context::Input>),
    Accounts(accounts::Request),
    Config,
    Feedback(interface::Event),
    Instructions(instructions::Request),
    Interface(interface::Prompt),
    Layout(layout::Viewport),
    Lifecycle(lifecycle::Request),
    Listener(listener::Request),
    Models(config::ModelRequest),
    Panel(Box<panel::Snapshot>),
    Sources(Vec<sources::File>),
    Stop(stop::Request),
    Tools(Box<tools::Event>),
    Theme,
    Keys,
    Mouse,
    Input(Box<input::Facts>),
    Account(Box<account::Event>),
    Provider(Box<provider::Event>),
    Status(Box<status::Status>),
    Commands(Box<commands::Request>),
}
