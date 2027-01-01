pub mod account;
pub mod accounts;
pub mod cache;
pub mod chat;
pub mod commands;
pub mod config;
pub mod context;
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

pub use crate::adapters::modal::Modal;
pub use crate::primitives::Imports;
use crate::{
    primitives::{Error, Module},
    protocol::Call,
    request::Request,
    runtime::{self, Program, Session},
};
use serde::de::DeserializeOwned;
use std::marker::PhantomData;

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
            crate::primitives::module(name, code)
        })
        .collect::<Vec<_>>();
    dependencies.sort_by_key(|module| module.name.starts_with("providers/registry/"));
    modules.splice(position..position, dependencies);
    let (program, _) = runtime::compile(session, modules).await?;
    Ok(Feature { program, contract })
}

pub async fn request<I, O: DeserializeOwned>(
    feature: &mut Feature<I, O>,
    input: I,
) -> Result<O, Error> {
    let request = (feature.contract.request)(input);
    let call = Call::Request(request);
    runtime::invoke(&mut feature.program, call, 0).await
}
