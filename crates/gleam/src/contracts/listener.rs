use super::{Contract, document, sources};
use crate::{
    Module,
    boundary::{self, count, text, variant},
    host,
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Request {
    Register,
    Update { state: State, event: Event },
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Reply {
    Registered {
        initial: State,
        scenarios: std::collections::BTreeMap<String, Preview>,
        subscriptions: Vec<Subscription>,
    },
    Updated {
        state: State,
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
    Mailbox(String),
    NeedsService,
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
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TurnOrigin {
    User,
    Compact,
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
    Fetched {
        key: String,
        result: Response,
        now: i64,
    },
    Inbox(Json),
    Identity(Json),
    Peers(Json),
    Queued(Json),
    PeerError(String),
    Submitted(String),
    Accepted,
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
    Fetch {
        key: String,
        request: Operation,
    },
    CancelFetch(String),
    CancelTimer(String),
    Exchange(Operation),
    ListPeers,
    Send {
        recipient: String,
        message: String,
        urgent: bool,
        reply_to: String,
    },
    Submit(String),
    Steer(String),
    Notice(String),
    Display(Vec<Badge>),
    SubmitWith(String, Vec<Badge>),
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub enum Tone {
    Quiet,
    Active,
    Positive,
    Negative,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub struct Badge {
    pub prefix: String,
    pub label: String,
    pub tone: Tone,
    pub suffix: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scope {
    Session,
    Turn,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Response {
    Received(Json),
    Refused { status: u16, retry_after: u32 },
    Unavailable(String),
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Operation {
    Get(String),
    Post { path: String, body: Json },
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct State(String);

const SOURCE: &str = include_str!("../../../../extensions/src/pank/listener.gleam");
const ENTRY: &str = "import handler
import pank/listener
import pank/list
import pank/scenario

pub fn scenarios(tools: listener.Text) -> List(scenario.Scenario(List(listener.Effect))) {
 let initial = handler.register().initial
 list.map(handler.scenarios(), fn(item: scenario.Scenario(listener.Envelope)) {
  scenario.Scenario(item.name, listener.replay(initial, item.input, tools, handler.update))
 })
}

fn checked(reg:listener.Registration(a), _: fn(a,listener.Event,listener.Text)->listener.Update(a)){ reg }
pub fn register(_: Bool) { checked(handler.register(),handler.update) }
pub fn update(input) {
 let #(state,event,tools) = input
 handler.update(state,event,tools)
}";

pub const LISTENER: Contract<Request, Reply> = Contract {
    modules: |source| {
        vec![
            host::module(
                "pank/document",
                include_str!("../../../../extensions/src/pank/document.gleam"),
            ),
            host::module("pank/sources", sources::SOURCE),
            super::list_module(),
            host::module(
                "pank/scenario",
                include_str!("../../../../extensions/src/pank/scenario.gleam"),
            ),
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
            ("Mailbox", &["directory: String"]),
            ("NeedsService", &[]),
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
            &["initial: a", "subscriptions: List(Subscription)"],
        )],
    )?;
    schema::variants(
        module,
        "StartReason",
        &[("Startup", &[]), ("New", &[]), ("Resume", &[])],
    )?;
    schema::variants(
        module,
        "TurnOrigin",
        &[
            ("User", &[]),
            ("Compact", &[]),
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
                    "arguments: pank/document.Json",
                    "entries: String",
                ],
            ),
            ("Fetched", &["key: String", "result: Response", "now: Int"]),
            ("Inbox", &["pank/document.Json"]),
            ("Identity", &["pank/document.Json"]),
            ("Peers", &["pank/document.Json"]),
            ("Queued", &["pank/document.Json"]),
            ("PeerError", &["String"]),
            ("Submitted", &["String"]),
            ("Accepted", &[]),
            (
                "ToolSettled",
                &["call: String", "name: String", "outcome: Outcome"],
            ),
        ],
    )?;
    schema::variants(
        module,
        "Response",
        &[
            ("Received", &["pank/document.Json"]),
            ("Refused", &["status: Int", "retry_after: Int"]),
            ("Unavailable", &["String"]),
        ],
    )?;
    schema::variants(
        module,
        "Operation",
        &[
            ("Get", &["path: String"]),
            ("Post", &["path: String", "body: pank/document.Json"]),
        ],
    )?;
    schema::variants(module, "Scope", &[("Session", &[]), ("Turn", &[])])?;
    schema::variants(
        module,
        "Tone",
        &[
            ("Quiet", &[]),
            ("Active", &[]),
            ("Positive", &[]),
            ("Negative", &[]),
        ],
    )?;
    schema::variants(
        module,
        "Badge",
        &[(
            "Badge",
            &[
                "prefix: String",
                "label: String",
                "tone: Tone",
                "suffix: String",
            ],
        )],
    )?;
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
            ("Report", &["name: String", "data: pank/document.Json"]),
            ("Fetch", &["key: String", "request: Operation"]),
            ("CancelFetch", &["String"]),
            ("CancelTimer", &["String"]),
            ("Exchange", &["Operation"]),
            ("ListPeers", &[]),
            (
                "Send",
                &[
                    "recipient: String",
                    "message: String",
                    "urgent: Bool",
                    "reply_to: String",
                ],
            ),
            ("Submit", &["String"]),
            ("Steer", &["String"]),
            ("Notice", &["String"]),
            ("Display", &["List(Badge)"]),
            ("SubmitWith", &["String", "List(Badge)"]),
        ],
    )?;
    schema::variants(
        module,
        "Update",
        &[("Updated", &["state: a", "effects: List(Effect)"])],
    )
}

fn encode_reason(reason: StartReason) -> Value {
    let index = match reason {
        StartReason::Startup => 0,
        StartReason::New => 1,
        StartReason::Resume => 2,
    };
    variant(index, [])
}

fn encode_origin(origin: TurnOrigin) -> Value {
    let index = match origin {
        TurnOrigin::User => 0,
        TurnOrigin::Compact => 1,
        TurnOrigin::Continuation => 2,
        TurnOrigin::WorkerNotice => 3,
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

fn encode(event: &Event) -> Result<Value, String> {
    let encoded = match event {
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
        } => {
            let input = serde_json::from_str(arguments).map_err(|error| error.to_string())?;
            variant(
                12,
                [
                    text(call),
                    text(name),
                    document::encode(&input)?,
                    text(entries),
                ],
            )
        }
        Event::ToolSettled {
            call,
            name,
            outcome,
        } => variant(21, [text(call), text(name), encode_outcome(*outcome)]),
        Event::Fetched { key, result, now } => {
            let response = match result {
                Response::Received(data) => variant(0, [document::encode(data)?]),
                Response::Refused {
                    status,
                    retry_after,
                } => variant(1, [count(*status), count(*retry_after)]),
                Response::Unavailable(reason) => variant(2, [text(reason)]),
            };
            variant(13, [text(key), response, count(*now)])
        }
        Event::Inbox(data) => variant(14, [document::encode(data)?]),
        Event::Identity(data) => variant(15, [document::encode(data)?]),
        Event::Peers(data) => variant(16, [document::encode(data)?]),
        Event::Queued(data) => variant(17, [document::encode(data)?]),
        Event::PeerError(reason) => variant(18, [text(reason)]),
        Event::Submitted(body) => variant(19, [text(body)]),
        Event::Accepted => variant(20, []),
    };
    Ok(encoded)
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
        (6, [Value::Text(directory)]) => fact_name(directory).map(Subscription::Mailbox),
        (7, []) => Ok(Subscription::NeedsService),
        (
            8,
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

fn operation(value: &Value) -> Result<Operation, String> {
    match record(value)? {
        (0, [Value::Text(path)]) => {
            let name = path.to_string();
            let operation = Operation::Get(name);
            Ok(operation)
        }
        (1, [Value::Text(path), body]) => Ok(Operation::Post {
            path: path.to_string(),
            body: document::decode(body)?,
        }),
        _ => {
            let reason = "Expected a request".into();
            Err(reason)
        }
    }
}
fn badge(item: &Value) -> Result<Badge, String> {
    let (
        0,
        [
            Value::Text(prefix),
            Value::Text(label),
            style,
            Value::Text(suffix),
        ],
    ) = record(item)?
    else {
        {
            let reason = "Invalid badge".into();
            return Err(reason);
        };
    };
    let tone = match record(style)? {
        (0, []) => Tone::Quiet,
        (1, []) => Tone::Active,
        (2, []) => Tone::Positive,
        (3, []) => Tone::Negative,
        _ => {
            let reason = "Invalid badge tone".into();
            return Err(reason);
        }
    };
    let clean = |text: &str| text.chars().filter(|c| !c.is_control()).collect::<String>();
    let label = clean(label);
    if label.trim().is_empty() {
        {
            let reason = "Missing badge label".into();
            return Err(reason);
        };
    }
    Ok(Badge {
        prefix: clean(prefix),
        label,
        tone,
        suffix: clean(suffix),
    })
}

fn badges(item: &Value) -> Result<Vec<Badge>, String> {
    let Value::List(items) = item else {
        {
            let reason = "Expected badges".into();
            return Err(reason);
        };
    };
    let rows = run::items(items)
        .map(badge)
        .collect::<Result<Vec<_>, _>>()?;
    if rows.is_empty() {
        {
            let reason = "Missing badges".into();
            return Err(reason);
        };
    }
    Ok(rows)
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
        (5, [Value::Text(name), data]) => {
            let value = document::decode(data)?.to_string();
            Ok(Effect::Publish {
                name: fact_name(name)?,
                value: sources::Fact::Text { value },
            })
        }
        (6, [Value::Text(key), request]) if !key.trim().is_empty() => Ok(Effect::Fetch {
            key: key.to_string(),
            request: operation(request)?,
        }),
        (7, [Value::Text(key)]) => {
            let name = key.to_string();
            let operation = Effect::CancelFetch(name);
            Ok(operation)
        }
        (8, [Value::Text(key)]) => {
            let name = key.to_string();
            let operation = Effect::CancelTimer(name);
            Ok(operation)
        }
        (9, [request]) => operation(request).map(Effect::Exchange),
        (10, []) => Ok(Effect::ListPeers),
        (
            11,
            [
                Value::Text(recipient),
                Value::Text(message),
                Value::Boolean(urgent),
                Value::Text(reply_to),
            ],
        ) => Ok(Effect::Send {
            recipient: recipient.to_string(),
            message: message.to_string(),
            urgent: *urgent,
            reply_to: reply_to.to_string(),
        }),
        (12, [Value::Text(body)]) => {
            let name = body.to_string();
            let operation = Effect::Submit(name);
            Ok(operation)
        }
        (13, [Value::Text(body)]) => {
            let name = body.to_string();
            let operation = Effect::Steer(name);
            Ok(operation)
        }
        (14, [Value::Text(body)]) => {
            let name = body.to_string();
            let operation = Effect::Notice(name);
            Ok(operation)
        }
        (15, [rows]) => badges(rows).map(Effect::Display),
        (16, [Value::Text(body), rows]) => {
            let message = body.to_string();
            let cards = badges(rows)?;
            let effect = Effect::SubmitWith(message, cards);
            Ok(effect)
        }
        _ => {
            let reason = "Invalid listener effect".into();
            Err(reason)
        }
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Preview {
    pub facts: sources::Facts,
    pub rows: Vec<Presentation>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Presentation {
    Cards(Vec<Badge>),
    Message(String),
    Notice(String),
}

fn project(mut preview: Preview, item: &Value) -> Result<Preview, String> {
    match effect(item)? {
        Effect::Publish { name, value } => {
            preview.facts.insert(name, value);
        }
        Effect::Withdraw(name) => {
            preview.facts.remove(&name);
        }
        Effect::Display(rows) | Effect::SubmitWith(_, rows) => {
            let row = Presentation::Cards(rows);
            preview.rows.push(row);
        }
        Effect::Submit(body) | Effect::Steer(body) => {
            let row = Presentation::Message(body);
            preview.rows.push(row);
        }
        Effect::Notice(body) => {
            let row = Presentation::Notice(body);
            preview.rows.push(row);
        }
        Effect::Respond(result) => {
            let body = match result {
                Ok(reply) => reply["content"]
                    .as_str()
                    .ok_or("Missing tool content")?
                    .to_owned(),
                Err(reason) => reason,
            };
            let row = Presentation::Notice(body);
            preview.rows.push(row);
        }
        Effect::Timer { .. }
        | Effect::CancelTimer(_)
        | Effect::Fetch { .. }
        | Effect::CancelFetch(_)
        | Effect::Exchange(_)
        | Effect::ListPeers
        | Effect::Send { .. } => (),
    }
    Ok(preview)
}

fn scenarios(
    program: &run::Program,
    modules: &[Module],
) -> Result<std::collections::BTreeMap<String, Preview>, String> {
    let helpers = variant(0, [Value::Split, Value::ContainsIgnoreCase, Value::Bytes]);
    let Value::List(items) = boundary::enter(program, modules, "scenarios", helpers)? else {
        let reason = "Expected listener scenarios".into();
        return Err(reason);
    };
    let mut catalog = std::collections::BTreeMap::new();
    for item in run::items(&items) {
        let (0, [Value::Text(name), Value::List(effects)]) = record(item)? else {
            let reason = "Expected a named listener scenario".into();
            return Err(reason);
        };
        let id = fact_name(name).map_err(|reason| format!("Invalid scenario: {reason}"))?;
        let initial = Preview::default();
        let preview = run::items(effects).try_fold(initial, project)?;
        if catalog.insert(id, preview).is_some() {
            return Err(format!("Duplicate scenario: {name}"));
        }
    }
    if catalog.is_empty() {
        let reason = "Provide at least one listener scenario".into();
        return Err(reason);
    }
    Ok(catalog)
}

pub(super) fn answer(
    program: &run::Program,
    modules: &[Module],
    request: Request,
) -> Result<Reply, String> {
    let (entry, input) = match &request {
        Request::Register => ("register", Value::Boolean(true)),
        Request::Update { state, event } => {
            let mut decoder = serde_json::Deserializer::from_str(&state.0);
            decoder.disable_recursion_limit();
            let state = Value::deserialize(&mut decoder).map_err(|error| error.to_string())?;
            let helpers = variant(0, [Value::Split, Value::ContainsIgnoreCase, Value::Bytes]);
            let fields = [state, encode(event)?, helpers];
            let tuple = fields.into();
            ("update", Value::Tuple(tuple))
        }
    };
    let reply = boundary::enter(program, modules, entry, input)?;
    let (0, [state, Value::List(items)]) = record(&reply)? else {
        let reason = format!("Invalid reply from listener {entry}");
        return Err(reason);
    };
    let serialized = serde_json::to_string(state).map_err(|error| error.to_string())?;
    let state = State(serialized);
    let items = run::items(items);
    match request {
        Request::Register => Ok(Reply::Registered {
            initial: state,
            scenarios: scenarios(program, modules)?,
            subscriptions: items.map(subscription).collect::<Result<_, _>>()?,
        }),
        Request::Update { .. } => Ok(Reply::Updated {
            state,
            effects: items.map(effect).collect::<Result<_, _>>()?,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::{LISTENER, Presentation, Reply, Request};
    use crate::{Profile, compiler};

    fn register(
        source: &str,
    ) -> Result<std::collections::BTreeMap<String, super::Preview>, String> {
        let modules = (LISTENER.modules)(source);
        let mut compiler = compiler::new();
        let mut profile = Profile::default();
        let program = compiler::compile(&mut compiler, &modules, &mut profile)?;
        let reply = super::answer(&program, &modules, Request::Register)?;
        match reply {
            Reply::Registered { scenarios, .. } => Ok(scenarios),
            Reply::Updated { .. } => {
                let reason = "Expected registration".to_owned();
                Err(reason)
            }
        }
    }

    #[test]
    fn listener_scenarios_are_required_and_render_from_initial_state() -> Result<(), String> {
        let source = include_str!("../../../../tests/fixtures/shout.gleam");
        let missing = source.replace("pub fn scenarios", "pub fn examples");
        assert!(register(&missing).is_err());
        let scenarios = register(source)?;
        assert!(
            matches!(scenarios["loud"].rows.as_slice(), [Presentation::Notice(body)] if body == "LOUD!")
        );
        Ok(())
    }

    #[test]
    fn bundled_scenarios_project_cards_and_messages() -> Result<(), String> {
        let source = include_str!("../../../../extensions/src/listeners/woodpecker.gleam");
        let scenarios = register(source)?;
        assert!(
            matches!(scenarios["running"].rows.last(), Some(Presentation::Cards(cards)) if cards[0].label == "Running")
        );
        assert!(
            matches!(scenarios["failure"].rows.last(), Some(Presentation::Cards(cards)) if cards[0].label == "Failed")
        );
        assert!(
            matches!(scenarios["monitoring-error"].rows.last(), Some(Presentation::Cards(cards)) if cards[0].label == "Monitoring error")
        );
        let source = include_str!("../../../../extensions/src/listeners/messenger.gleam");
        let scenarios = register(source)?;
        assert!(
            matches!(scenarios["incoming"].rows.as_slice(), [Presentation::Message(body)] if body.contains("Ready for review"))
        );
        assert!(scenarios["unread"].rows.is_empty());
        assert!(scenarios["unread"].facts.contains_key("unread"));
        Ok(())
    }
}
