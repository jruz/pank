pub mod account;
pub mod accounts;
pub mod cache;
mod catalog;
pub mod chat;
pub mod commands;
pub mod config;
pub mod context;
mod document;
pub mod editor;
pub mod input;
pub mod instructions;
pub mod interface;
pub mod layout;
pub mod lifecycle;
pub mod listener;
pub mod panel;
pub mod provider;
pub mod scenario;
pub mod sources;
pub mod status;
pub mod stop;
pub mod theme;
pub mod tools;
mod ui_schema;
use crate::{Call, Error, Module, Program, Session, boundary, run, schema};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::marker::PhantomData;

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

pub(super) fn answer(
    program: &run::Program,
    modules: &[Module],
    request: Request,
) -> Result<Vec<u8>, rmp_serde::encode::Error> {
    match request {
        Request::Scenarios(surface) => {
            let result = scenario::render(program, modules, &surface);
            rmp_serde::to_vec(&result)
        }
        Request::Cache(input) => {
            let result = cache::render(program, modules, input);
            rmp_serde::to_vec(&result)
        }
        Request::Chat(input) => chat::answer(program, modules, *input),
        Request::Context(input) => context::answer(program, modules, *input),
        Request::Accounts(request) => {
            let result = accounts::handle(program, modules, request);
            rmp_serde::to_vec(&result)
        }
        Request::Config => {
            let result = config::settings(program, modules);
            rmp_serde::to_vec(&result)
        }
        Request::Feedback(event) => {
            let result = interface::feedback(program, modules, event);
            rmp_serde::to_vec(&result)
        }
        Request::Instructions(request) => {
            let result = instructions::answer(program, modules, request);
            rmp_serde::to_vec(&result)
        }
        Request::Interface(prompt) => {
            let result = interface::render(program, modules, &prompt);
            rmp_serde::to_vec(&result)
        }
        Request::Layout(size) => {
            let result = layout::render(program, modules, size);
            rmp_serde::to_vec(&result)
        }
        Request::Lifecycle(request) => {
            let result = lifecycle::answer(program, modules, request);
            rmp_serde::to_vec(&result)
        }
        Request::Listener(request) => {
            let result = listener::answer(program, modules, request);
            rmp_serde::to_vec(&result)
        }
        Request::Models(request) => {
            let result = config::models(program, modules, request);
            rmp_serde::to_vec(&result)
        }
        Request::Panel(snapshot) => {
            let result = panel::render(program, modules, &snapshot);
            rmp_serde::to_vec(&result)
        }
        Request::Sources(files) => {
            let result = sources::render(program, modules, &files);
            rmp_serde::to_vec(&result)
        }
        Request::Stop(request) => {
            let result = stop::answer(program, modules, request);
            rmp_serde::to_vec(&result)
        }
        Request::Tools(event) => {
            let result = tools::answer(program, modules, *event);
            rmp_serde::to_vec(&result)
        }
        Request::Theme => {
            let result = theme::render(program, modules);
            rmp_serde::to_vec(&result)
        }
        Request::Keys => {
            let result = editor::keys(program, modules);
            rmp_serde::to_vec(&result)
        }
        Request::Mouse => {
            let result = editor::mouse(program, modules);
            rmp_serde::to_vec(&result)
        }
        Request::Input(data) => {
            let result = input::render(program, modules, &data);
            rmp_serde::to_vec(&result)
        }
        Request::Account(event) => {
            let result = account::update(program, modules, &event);
            rmp_serde::to_vec(&result)
        }
        Request::Provider(event) => {
            let result = provider::handle(program, modules, &event);
            rmp_serde::to_vec(&result)
        }
        Request::Status(status) => {
            let result = status::render(program, modules, &status);
            rmp_serde::to_vec(&result)
        }
        Request::Commands(request) => commands::answer(program, modules, *request),
    }
}

pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    match module.name.as_str() {
        "pank/chat" => chat::validate(module),
        "pank/context" => context::validate(module),
        "pank/accounts" => accounts::validate(module),
        "pank/config" => config::validate(module),
        "pank/editor" => editor::validate(module),
        "pank/input" => input::validate(module),
        "pank/instructions" => instructions::validate(module),
        "pank/interface" => interface::validate(module),
        "pank/layout" => layout::validate(module),
        "pank/lifecycle" => lifecycle::validate(module),
        "pank/listener" => listener::validate(module),
        "pank/panel" => panel::validate(module),
        "pank/sources" => sources::validate(module),
        "pank/account" => account::validate(module),
        "pank/document" => document::validate(module),
        "pank/provider" => provider::validate(module),
        "pank/status" => ui_schema::validate(module),
        "pank/stop" => stop::validate(module),
        "pank/tools" => tools::validate(module),
        "pank/theme" => theme::validate(module),
        "pank/commands" => commands::validate(module),
        "pank/help" => commands::validate_help(module),
        "pank/facts" => boundary::validate_facts(module),
        "pank/actions" => {
            schema::variants(
                module,
                "Event",
                &[
                    (
                        "Selected",
                        &[
                            "provider: pank/facts.ProviderId",
                            "model: pank/facts.ModelId",
                        ],
                    ),
                    ("Resized", &["width: pank/facts.Columns"]),
                ],
            )?;
            schema::variants(
                module,
                "Effect",
                &[
                    (
                        "Select",
                        &[
                            "provider: pank/facts.ProviderId",
                            "model: pank/facts.ModelId",
                        ],
                    ),
                    ("Shell", &["command: String"]),
                ],
            )
        }
        _ => Ok(()),
    }
}

fn list_module() -> Module {
    let source = include_str!("../../../extensions/src/pank/list.gleam");
    crate::host::module("pank/list", source)
}

pub struct Contract<I, O> {
    modules: fn(&str) -> Vec<Module>,
    request: fn(I) -> Request,
    reply: PhantomData<fn() -> O>,
}

pub struct Feature<I: 'static, O: 'static> {
    program: Program,
    contract: &'static Contract<I, O>,
}

pub async fn load<I, O>(
    session: &mut Session,
    contract: &'static Contract<I, O>,
    source: &str,
) -> Result<Feature<I, O>, Error> {
    let imports = Imports::new();
    load_with_imports(session, contract, source, &imports).await
}

pub type Imports = std::collections::BTreeMap<String, String>;

pub async fn load_with_imports<I, O>(
    session: &mut Session,
    contract: &'static Contract<I, O>,
    source: &str,
    imports: &Imports,
) -> Result<Feature<I, O>, Error> {
    let mut modules = (contract.modules)(source);
    let position = modules
        .iter()
        .take_while(|module| module.name.starts_with("pank/"))
        .count();
    let mut dependencies = imports
        .iter()
        .map(|(key, code)| {
            let name = key.trim_end_matches(".gleam");
            crate::host::module(name, code)
        })
        .collect::<Vec<_>>();
    dependencies.sort_by_key(|module| module.name.starts_with("providers/registry/"));
    modules.splice(position..position, dependencies);
    let (program, _) = crate::compile(session, modules).await?;
    Ok(Feature { program, contract })
}

pub async fn request<I, O: DeserializeOwned>(
    feature: &mut Feature<I, O>,
    input: I,
) -> Result<O, Error> {
    let request = (feature.contract.request)(input);
    let call = Call::Request(request);
    crate::invoke(&mut feature.program, call, 0).await
}
