use super::{Contract, sources};
use crate::{
    Module,
    boundary::{self, text, variant},
    host,
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Request {
    Register,
    Update { state: String, event: Event },
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Reply {
    Registered {
        initial: String,
        subscriptions: Vec<Subscription>,
    },
    Updated {
        state: String,
        effects: Vec<Effect>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Subscription {
    Sessions,
    Turns,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Event {
    Opened,
    Attached(bool),
    Closing,
    TurnStarted,
    TurnFinished(Outcome),
    Elapsed(String),
    Denied(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Done,
    Cancelled,
    Failed,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Effect {
    Timer {
        key: String,
        milliseconds: u64,
        scope: Scope,
    },
    Publish {
        name: String,
        value: sources::Fact,
    },
    Withdraw(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scope {
    Session,
    Turn,
}

const SOURCE: &str = include_str!("../../../../extensions/src/pank/listener.gleam");
const ENTRY: &str = "import handler
import pank/listener

pub fn register(_: Bool) -> listener.Registration { handler.register() }

pub fn update(input: #(String, listener.Event)) -> listener.Update {
  handler.update(input.0, input.1)
}";

pub const LISTENER: Contract<Request, Reply> = Contract {
    modules: |source| {
        vec![
            host::module("pank/sources", sources::SOURCE),
            host::module("pank/listener", SOURCE),
            host::module("handler", source),
            host::module("pank_entry", ENTRY),
        ]
    },
    request: super::Request::Listener,
    reply: std::marker::PhantomData,
};

pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::variants(module, "Subscription", &[("Sessions", &[]), ("Turns", &[])])?;
    schema::variants(
        module,
        "Registration",
        &[(
            "Registered",
            &["initial: String", "subscriptions: List(Subscription)"],
        )],
    )?;
    schema::variants(
        module,
        "Outcome",
        &[("Done", &[]), ("Cancelled", &[]), ("Failed", &[])],
    )?;
    schema::variants(
        module,
        "Event",
        &[
            ("Opened", &[]),
            ("Attached", &["Bool"]),
            ("Closing", &[]),
            ("TurnStarted", &[]),
            ("TurnFinished", &["Outcome"]),
            ("Elapsed", &["String"]),
            ("Denied", &["String"]),
        ],
    )?;
    schema::variants(module, "Scope", &[("Session", &[]), ("Turn", &[])])?;
    schema::variants(
        module,
        "Effect",
        &[
            (
                "Timer",
                &["key: String", "milliseconds: Int", "scope: Scope"],
            ),
            ("Publish", &["name: String", "value: pank/sources.Fact"]),
            ("Withdraw", &["String"]),
        ],
    )?;
    schema::variants(
        module,
        "Update",
        &[("Updated", &["state: String", "effects: List(Effect)"])],
    )
}

fn encode(event: &Event) -> Value {
    match event {
        Event::Opened => variant(0, []),
        Event::Attached(active) => variant(1, [Value::Boolean(*active)]),
        Event::Closing => variant(2, []),
        Event::TurnStarted => variant(3, []),
        Event::TurnFinished(outcome) => {
            let index = match outcome {
                Outcome::Done => 0,
                Outcome::Cancelled => 1,
                Outcome::Failed => 2,
            };
            let result = variant(index, []);
            variant(4, [result])
        }
        Event::Elapsed(key) => variant(5, [text(key)]),
        Event::Denied(reason) => variant(6, [text(reason)]),
    }
}

fn record(item: &Value) -> Result<(usize, &[Value]), String> {
    let Value::Record(r) = item else {
        let reason = "Expected a listener record".into();
        return Err(reason);
    };
    Ok((r.shape.index, &r.fields))
}

fn subscription(item: &Value) -> Result<Subscription, String> {
    match record(item)? {
        (0, []) => Ok(Subscription::Sessions),
        (1, []) => Ok(Subscription::Turns),
        _ => {
            let reason = "Invalid listener subscription".into();
            Err(reason)
        }
    }
}

fn timer(key: &str, delay: i64, scope: &Value) -> Result<Effect, String> {
    if key.trim().is_empty() {
        let reason = "Timer keys cannot be blank".into();
        return Err(reason);
    }
    let Ok(milliseconds @ 1..=86_400_000) = u64::try_from(delay) else {
        let reason = "Timer delay must be 1 to 86400000 milliseconds".into();
        return Err(reason);
    };
    let scope = match record(scope)? {
        (0, []) => Scope::Session,
        (1, []) => Scope::Turn,
        _ => {
            let reason = "Invalid timer scope".into();
            return Err(reason);
        }
    };
    Ok(Effect::Timer {
        key: key.to_owned(),
        milliseconds,
        scope,
    })
}

fn fact_name(name: &str) -> Result<String, String> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    {
        let reason = format!("Invalid listener fact name: {name:?}");
        return Err(reason);
    }
    let name = name.to_owned();
    Ok(name)
}

fn fact(item: &Value) -> Result<sources::Fact, String> {
    match record(item)? {
        (0, []) => Ok(sources::Fact::Missing),
        (1, []) => Ok(sources::Fact::Invalid),
        (2, [Value::Integer(done), Value::Integer(total)]) if 0 <= *done && done <= total => {
            Ok(sources::Fact::Ready {
                completed: *done,
                total: *total,
            })
        }
        (3, [Value::Text(value)]) => Ok(sources::Fact::Text {
            value: value.to_string(),
        }),
        _ => {
            let reason = "Invalid published fact".into();
            Err(reason)
        }
    }
}

fn effect(item: &Value) -> Result<Effect, String> {
    match record(item)? {
        (0, [Value::Text(key), Value::Integer(delay), scope]) => timer(key, *delay, scope),
        (1, [Value::Text(name), value]) => Ok(Effect::Publish {
            name: fact_name(name)?,
            value: fact(value)?,
        }),
        (2, [Value::Text(name)]) => fact_name(name).map(Effect::Withdraw),
        _ => {
            let reason = "Invalid listener effect".into();
            Err(reason)
        }
    }
}

pub(super) fn answer(
    program: &run::Program,
    modules: &[Module],
    request: Request,
) -> Result<Reply, String> {
    let (entry, input) = match &request {
        Request::Register => ("register", Value::Boolean(true)),
        Request::Update { state, event } => {
            let fields = [text(state), encode(event)];
            let tuple = fields.into();
            ("update", Value::Tuple(tuple))
        }
    };
    let reply = boundary::enter(program, modules, entry, input)?;
    let (0, [Value::Text(state), Value::List(items)]) = record(&reply)? else {
        let reason = format!("Invalid reply from listener {entry}");
        return Err(reason);
    };
    let items = run::items(items);
    match request {
        Request::Register => Ok(Reply::Registered {
            initial: state.to_string(),
            subscriptions: items.map(subscription).collect::<Result<_, _>>()?,
        }),
        Request::Update { .. } => Ok(Reply::Updated {
            state: state.to_string(),
            effects: items.map(effect).collect::<Result<_, _>>()?,
        }),
    }
}
