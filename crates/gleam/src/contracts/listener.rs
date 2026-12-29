use super::{Contract, sources};
use crate::{
    Module,
    boundary::{self, count, text, variant},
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

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Subscription {
    Sessions,
    Turns,
    Settlement,
    Workers,
    Prompts,
    ToolOutcomes,
    Tool {
        name: String,
        definition: serde_json::Value,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StartReason {
    Startup,
    New,
    Resume,
    Handoff,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TurnOrigin {
    User,
    Compact,
    Summary,
    Continuation,
    WorkerNotice,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Done,
    Cancelled,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkerState {
    Spawned,
    Resumed,
    Completed,
    Cancelled,
    Failed,
    Closed,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PromptKind {
    ApiKeys,
    LogViewer,
    Modal,
    Palette,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Event {
    Opened(StartReason),
    Attached(bool),
    Closing,
    TurnStarted(TurnOrigin),
    AttemptFinished(Outcome),
    TurnFinished(Outcome),
    AgentSettled(TurnOrigin, Outcome),
    WorkerTransition {
        id: String,
        role: String,
        state: WorkerState,
        active: u32,
    },
    PromptOpened(PromptKind),
    PromptClosed(PromptKind),
    Elapsed(String),
    Denied(String),
    Invoke {
        call: String,
        name: String,
        arguments: String,
        entries: String,
    },
    ToolSettled {
        call: String,
        name: String,
        outcome: Outcome,
    },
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
    Respond(Result<serde_json::Value, String>),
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
    schema::variants(
        module,
        "Subscription",
        &[
            ("Sessions", &[]),
            ("Turns", &[]),
            ("Settlement", &[]),
            ("Workers", &[]),
            ("Prompts", &[]),
            ("ToolOutcomes", &[]),
            (
                "Tool",
                &["name: String", "description: String", "parameters: String"],
            ),
        ],
    )?;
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
        "StartReason",
        &[
            ("Startup", &[]),
            ("New", &[]),
            ("Resume", &[]),
            ("Handoff", &[]),
        ],
    )?;
    schema::variants(
        module,
        "TurnOrigin",
        &[
            ("User", &[]),
            ("Compact", &[]),
            ("Summary", &[]),
            ("Continuation", &[]),
            ("WorkerNotice", &[]),
        ],
    )?;
    schema::variants(
        module,
        "Outcome",
        &[("Done", &[]), ("Cancelled", &[]), ("Failed", &[])],
    )?;
    schema::variants(
        module,
        "WorkerState",
        &[
            ("WorkerSpawned", &[]),
            ("WorkerResumed", &[]),
            ("WorkerCompleted", &[]),
            ("WorkerCancelled", &[]),
            ("WorkerFailed", &[]),
            ("WorkerClosed", &[]),
        ],
    )?;
    schema::variants(
        module,
        "PromptKind",
        &[
            ("ApiKeys", &[]),
            ("LogViewer", &[]),
            ("Modal", &[]),
            ("Palette", &[]),
        ],
    )?;
    schema::variants(
        module,
        "Event",
        &[
            ("Opened", &["StartReason"]),
            ("Attached", &["Bool"]),
            ("Closing", &[]),
            ("TurnStarted", &["TurnOrigin"]),
            ("AttemptFinished", &["Outcome"]),
            ("TurnFinished", &["Outcome"]),
            ("AgentSettled", &["TurnOrigin", "Outcome"]),
            (
                "WorkerTransition",
                &[
                    "id: String",
                    "role: String",
                    "state: WorkerState",
                    "active: Int",
                ],
            ),
            ("PromptOpened", &["PromptKind"]),
            ("PromptClosed", &["PromptKind"]),
            ("Elapsed", &["String"]),
            ("Denied", &["String"]),
            (
                "Invoke",
                &[
                    "call: String",
                    "name: String",
                    "arguments: String",
                    "entries: String",
                ],
            ),
            (
                "ToolSettled",
                &["call: String", "name: String", "outcome: Outcome"],
            ),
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
            (
                "Respond",
                &["content: String", "details: String", "entries: String"],
            ),
            ("Reject", &["String"]),
        ],
    )?;
    schema::variants(
        module,
        "Update",
        &[("Updated", &["state: String", "effects: List(Effect)"])],
    )
}

fn encode_reason(reason: StartReason) -> Value {
    let index = match reason {
        StartReason::Startup => 0,
        StartReason::New => 1,
        StartReason::Resume => 2,
        StartReason::Handoff => 3,
    };
    variant(index, [])
}

fn encode_origin(origin: TurnOrigin) -> Value {
    let index = match origin {
        TurnOrigin::User => 0,
        TurnOrigin::Compact => 1,
        TurnOrigin::Summary => 2,
        TurnOrigin::Continuation => 3,
        TurnOrigin::WorkerNotice => 4,
    };
    variant(index, [])
}

fn encode_outcome(outcome: Outcome) -> Value {
    let index = match outcome {
        Outcome::Done => 0,
        Outcome::Cancelled => 1,
        Outcome::Failed => 2,
    };
    variant(index, [])
}

fn encode_worker_state(state: WorkerState) -> Value {
    let index = match state {
        WorkerState::Spawned => 0,
        WorkerState::Resumed => 1,
        WorkerState::Completed => 2,
        WorkerState::Cancelled => 3,
        WorkerState::Failed => 4,
        WorkerState::Closed => 5,
    };
    variant(index, [])
}

fn encode_prompt(kind: PromptKind) -> Value {
    let index = match kind {
        PromptKind::ApiKeys => 0,
        PromptKind::LogViewer => 1,
        PromptKind::Modal => 2,
        PromptKind::Palette => 3,
    };
    variant(index, [])
}

fn encode(event: &Event) -> Value {
    match event {
        Event::Opened(reason) => variant(0, [encode_reason(*reason)]),
        Event::Attached(active) => variant(1, [Value::Boolean(*active)]),
        Event::Closing => variant(2, []),
        Event::TurnStarted(origin) => variant(3, [encode_origin(*origin)]),
        Event::AttemptFinished(outcome) => variant(4, [encode_outcome(*outcome)]),
        Event::TurnFinished(outcome) => variant(5, [encode_outcome(*outcome)]),
        Event::AgentSettled(origin, outcome) => {
            variant(6, [encode_origin(*origin), encode_outcome(*outcome)])
        }
        Event::WorkerTransition {
            id,
            role,
            state,
            active,
        } => {
            let total = count(*active);
            variant(
                7,
                [text(id), text(role), encode_worker_state(*state), total],
            )
        }
        Event::PromptOpened(kind) => variant(8, [encode_prompt(*kind)]),
        Event::PromptClosed(kind) => variant(9, [encode_prompt(*kind)]),
        Event::Elapsed(key) => variant(10, [text(key)]),
        Event::Denied(reason) => variant(11, [text(reason)]),
        Event::Invoke {
            call,
            name,
            arguments,
            entries,
        } => variant(12, [text(call), text(name), text(arguments), text(entries)]),
        Event::ToolSettled {
            call,
            name,
            outcome,
        } => variant(13, [text(call), text(name), encode_outcome(*outcome)]),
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
        (2, []) => Ok(Subscription::Settlement),
        (3, []) => Ok(Subscription::Workers),
        (4, []) => Ok(Subscription::Prompts),
        (5, []) => Ok(Subscription::ToolOutcomes),
        (
            6,
            [
                Value::Text(name),
                Value::Text(description),
                Value::Text(raw),
            ],
        ) => {
            let name = fact_name(name)?;
            let parameters: serde_json::Value =
                serde_json::from_str(raw).map_err(|error| error.to_string())?;
            if parameters["type"] != "object" {
                return Err(format!("Expected object parameters for {name}"));
            }
            let definition = serde_json::json!({"type":"function","name":name,"description":description.to_string(),"parameters":parameters,"strict":false});
            Ok(Subscription::Tool { name, definition })
        }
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
        (3, [Value::Text(content), Value::Text(details), Value::Text(raw)]) => {
            let entries: Vec<serde_json::Value> =
                serde_json::from_str(raw).map_err(|error| error.to_string())?;
            for entry in &entries {
                if entry["namespace"].as_str().is_none_or(str::is_empty)
                    || entry.get("data").is_none()
                {
                    let reason = "Expected namespace and data in tool entry".into();
                    return Err(reason);
                }
            }
            let value = serde_json::json!({"content":content.to_string(),"details":details.to_string(),"entries":entries,"status":"success"});
            let reply = Ok(value);
            {
                let effect = Effect::Respond(reply);
                Ok(effect)
            }
        }
        (4, [Value::Text(reason)]) => {
            let message = reason.to_string();
            let reply = Err(message);
            {
                let effect = Effect::Respond(reply);
                Ok(effect)
            }
        }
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
