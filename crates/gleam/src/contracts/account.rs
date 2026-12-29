use super::{
    Contract, Request,
    document::{decode, encode, record},
    provider::{self, Authentication},
};
use crate::{
    Module,
    boundary::{self, count, text, variant},
    host,
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

#[derive(Debug, Serialize, Deserialize)]
pub enum Stage {
    Release(u32),
    Catalog(String, u32),
    Balance(String),
    Models(String),
    Endpoint,
    Report(String),
    End,
}
#[derive(Serialize, Deserialize)]
pub enum Event {
    Subscribe,
    Command {
        arguments: String,
        base: String,
    },
    Resume(Stage),
    Response {
        stage: Stage,
        status: Option<u16>,
        failure: String,
        retry_after: u32,
        body: Json,
        base: String,
        saved: Vec<Json>,
    },
    Stored {
        stage: Stage,
        base: String,
    },
    InvalidBase,
}
#[derive(Debug, Serialize, Deserialize)]
pub enum Effect {
    Listen(String),
    Notice(String, Stage),
    Request {
        url: String,
        auth: Authentication,
        headers: Vec<(String, String)>,
        next: Stage,
    },
    Timer(u64, Stage),
    SaveModels(Vec<Json>, Stage),
    SaveBase(String),
    ResetBase,
    Done,
}
const ENTRY: &str = "import handler
import pank/account
pub fn update(event: account.Event) -> account.Effect {handler.update(event)}";
pub const HANDLER: Contract<Event, Effect> = Contract {
    modules: |source| {
        vec![
            host::module(
                "pank/document",
                include_str!("../../../../extensions/src/pank/document.gleam"),
            ),
            host::module(
                "pank/provider",
                include_str!("../../../../extensions/src/pank/provider.gleam"),
            ),
            host::module(
                "pank/account",
                include_str!("../../../../extensions/src/pank/account.gleam"),
            ),
            host::module("handler", source),
            host::module("pank_entry", ENTRY),
        ]
    },
    request: |event| {
        let data = Box::new(event);
        Request::Account(data)
    },
    reply: std::marker::PhantomData,
};
pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::variants(
        module,
        "Stage",
        &[
            ("Release", &["attempt: Int"]),
            ("Catalog", &["version: String", "attempt: Int"]),
            ("Balance", &["base: String"]),
            ("Models", &["base: String"]),
            ("Endpoint", &[]),
            ("Report", &["String"]),
            ("End", &[]),
        ],
    )?;
    schema::variants(
        module,
        "Event",
        &[
            ("Subscribe", &[]),
            ("Command", &["arguments: String", "base: String"]),
            ("Resume", &["Stage"]),
            (
                "Response",
                &[
                    "stage: Stage",
                    "status: Int",
                    "failure: String",
                    "retry_after: Int",
                    "body: pank/document.Json",
                    "base: String",
                    "saved: List(pank/document.Json)",
                ],
            ),
            ("Stored", &["stage: Stage", "base: String"]),
            ("InvalidBase", &[]),
        ],
    )?;
    schema::variants(
        module,
        "Effect",
        &[
            ("Listen", &["String"]),
            ("Notice", &["text: String", "next: Stage"]),
            (
                "Request",
                &[
                    "url: String",
                    "auth: pank/provider.Authentication",
                    "headers: List(pank/provider.Header)",
                    "next: Stage",
                ],
            ),
            ("Timer", &["milliseconds: Int", "next: Stage"]),
            (
                "SaveModels",
                &["rows: List(pank/document.Json)", "next: Stage"],
            ),
            ("SaveBase", &["String"]),
            ("ResetBase", &[]),
            ("Done", &[]),
        ],
    )
}
fn stage(s: &Stage) -> Value {
    match s {
        Stage::Release(n) => variant(0, [count(*n)]),
        Stage::Catalog(v, n) => variant(1, [text(v), count(*n)]),
        Stage::Balance(base) => variant(2, [text(base)]),
        Stage::Models(base) => variant(3, [text(base)]),
        Stage::Endpoint => variant(4, []),
        Stage::Report(message) => variant(5, [text(message)]),
        Stage::End => variant(6, []),
    }
}
fn next(s: &Value) -> Result<Stage, String> {
    match record(s)? {
        (0, [Value::Integer(n)]) => {
            let attempt = u32::try_from(*n).map_err(|e| e.to_string())?;
            let stage = Stage::Release(attempt);
            Ok(stage)
        }
        (1, [Value::Text(v), Value::Integer(n)]) => {
            let attempt = u32::try_from(*n).map_err(|e| e.to_string())?;
            let version = v.to_string();
            let stage = Stage::Catalog(version, attempt);
            Ok(stage)
        }
        (2, [Value::Text(base)]) => {
            let text = base.to_string();
            let value = Stage::Balance(text);
            Ok(value)
        }
        (3, [Value::Text(base)]) => {
            let text = base.to_string();
            let value = Stage::Models(text);
            Ok(value)
        }
        (4, []) => Ok(Stage::Endpoint),
        (5, [Value::Text(message)]) => {
            let text = message.to_string();
            let value = Stage::Report(text);
            Ok(value)
        }
        (6, []) => Ok(Stage::End),
        _ => {
            let reason = "Invalid account continuation".into();
            Err(reason)
        }
    }
}
fn input(event: &Event) -> Result<Value, String> {
    let value = match event {
        Event::Subscribe => variant(0, []),
        Event::Command { arguments, base } => variant(1, [text(arguments), text(base)]),
        Event::Resume(s) => variant(2, [stage(s)]),
        Event::Response {
            stage: s,
            status,
            failure,
            retry_after,
            body,
            base,
            saved,
        } => {
            let rows = saved.iter().map(encode).collect::<Result<Vec<_>, _>>()?;
            variant(
                3,
                [
                    stage(s),
                    match status {
                        Some(code) => count(*code),
                        None => count(0),
                    },
                    text(failure),
                    count(*retry_after),
                    encode(body)?,
                    text(base),
                    {
                        let entries = rows.into_iter();
                        run::list(entries, None)
                    },
                ],
            )
        }
        Event::Stored { stage: s, base } => variant(4, [stage(s), text(base)]),
        Event::InvalidBase => variant(5, []),
    };
    Ok(value)
}
pub(super) fn update(
    program: &run::Program,
    modules: &[Module],
    event: &Event,
) -> Result<Effect, String> {
    let data = input(event)?;
    let result = boundary::enter(program, modules, "update", data)?;
    match record(&result)? {
        (0, [Value::Text(name)]) => {
            let text = name.to_string();
            let value = Effect::Listen(text);
            Ok(value)
        }
        (1, [Value::Text(message), s]) => {
            let text = message.to_string();
            let stage = next(s)?;
            let value = Effect::Notice(text, stage);
            Ok(value)
        }
        (2, [Value::Text(url), auth, headers, s]) => Ok(Effect::Request {
            url: url.to_string(),
            auth: provider::auth(auth)?,
            headers: provider::list(headers, provider::header)?,
            next: next(s)?,
        }),
        (3, [Value::Integer(ms), s]) => {
            let delay = u64::try_from(*ms).map_err(|e| e.to_string())?;
            let stage = next(s)?;
            let effect = Effect::Timer(delay, stage);
            Ok(effect)
        }
        (4, [rows, s]) => {
            let data = provider::list(rows, decode)?;
            let stage = next(s)?;
            let value = Effect::SaveModels(data, stage);
            Ok(value)
        }
        (5, [Value::Text(url)]) => {
            let text = url.to_string();
            let value = Effect::SaveBase(text);
            Ok(value)
        }
        (6, []) => Ok(Effect::ResetBase),
        (7, []) => Ok(Effect::Done),
        _ => {
            let reason = "Invalid account effect".into();
            Err(reason)
        }
    }
}
