use super::document::{decode, encode, record};
use crate::{
    boundary::{self, count, text, variant},
    domain, primitives,
    primitives::Module,
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

#[derive(Serialize, Deserialize)]
pub struct Build {
    pub elapsed_seconds: i64,
    pub model: domain::ModelId,
    pub effort: String,
    pub instructions: String,
    pub history: Vec<Json>,
    pub tools: Json,
    pub settings: Json,
    pub cache: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub enum Event {
    Build(Box<Build>),
    Stream(Json),
    Normalize(Json),
    Parts(Vec<Json>),
    Rejection {
        status: String,
        body: Json,
        now: i64,
    },
    Status(Json),
    QuotaSlot(u32),
    Describe(String),
    AcpConfig,
    AcpUsage(Json),
    Launch {
        instructions: String,
        tools: Json,
    },
    Select {
        model: domain::ModelId,
        effort: String,
    },
    Resume(Json),
    Input {
        restore: bool,
        history: Vec<Json>,
        note: Json,
        completion: Json,
        state: Box<State>,
    },
    Line {
        raw: Json,
        state: Box<State>,
    },
    Replay(Json),
    ToolOutput {
        id: String,
        content: Json,
    },
    Invocation(Json),
    Entry(Json),
    ResultEntry {
        id: String,
        content: Json,
        elapsed: i64,
        status: Json,
        details: Json,
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Stream {
    Text(String),
    Failure(String),
    Failed(Json),
    Completed {
        output: Vec<Json>,
        usage: Option<Json>,
    },
    Limits(Json),
    Reasoning(bool),
    Message,
    Ignore,
}
#[derive(Debug, Serialize, Deserialize)]
pub enum WindowSlot {
    Short,
    Long,
    Untracked,
}
#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    Body(Json),
    Stream(Stream),
    Refused {
        message: String,
    },
    Slot(WindowSlot),
    Item(Json),
    Content(Json),
    Rejected {
        message: String,
        limit: Option<Limit>,
    },
    Windows(Vec<Json>),
    Balance(String),
    Unavailable,
    Profile(Box<Profile>),
    Configuration(Json),
    Usage(Json),
    Launched(Json, Box<State>),
    Selection(Json),
    Arguments(Vec<String>),
    Lines(Vec<Json>, Box<State>),
    Activity(Json, Box<State>),
    Record(Json),
    Invocation(Option<(Json, Json)>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Limit {
    pub resets_at: Option<u64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct State {
    tools: Json,
    items: Vec<Json>,
    usage: Json,
    tokens: Json,
    error: Json,
    rejection: Json,
    anchor: Json,
    results: Vec<Json>,
    waiting: Vec<Json>,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Profile {
    pub label: String,
    pub cache: u32,
    pub models: Vec<Model>,
    pub interface: Interface,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Model {
    pub name: String,
    pub context: u32,
    pub levels: Vec<String>,
}
#[derive(Debug, Serialize, Deserialize)]
pub enum Interface {
    Http {
        endpoint: String,
        auth: Authentication,
        headers: Vec<(String, String)>,
        session: Vec<String>,
        windows: Vec<Window>,
        status: String,
        poll: Option<std::num::NonZeroU32>,
    },
    Process,
    Acp,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Window {
    pub headers: [String; 3],
    pub path: String,
}
#[derive(Debug, Serialize, Deserialize)]
pub enum Authentication {
    Anonymous,
    Chatgpt,
    Bearer(String),
    Key(String, String),
}

const ENTRY: &str = "import adapter
import pank/provider
pub fn handle(event: provider.Event) -> provider.Reply { adapter.handle(event) }";

pub fn modules(source: &str) -> Vec<Module> {
    vec![
        primitives::module(
            "pank/document",
            include_str!("../../../../extensions/src/pank/document.gleam"),
        ),
        primitives::list_module(),
        primitives::module(
            "pank/balance",
            include_str!("../../../../extensions/src/pank/balance.gleam"),
        ),
        primitives::module(
            "pank/provider",
            include_str!("../../../../extensions/src/pank/provider.gleam"),
        ),
        primitives::module(
            "providers/responses/history",
            include_str!("../../../../extensions/src/providers/responses/history.gleam"),
        ),
        primitives::module(
            "providers/responses/request",
            include_str!("../../../../extensions/src/providers/responses/request.gleam"),
        ),
        primitives::module(
            "providers/responses/rejection",
            include_str!("../../../../extensions/src/providers/responses/rejection.gleam"),
        ),
        primitives::module(
            "providers/responses/stream",
            include_str!("../../../../extensions/src/providers/responses/stream.gleam"),
        ),
        primitives::module(
            "providers/responses",
            include_str!("../../../../extensions/src/providers/responses.gleam"),
        ),
        primitives::module("adapter", source),
        primitives::module("pank_entry", ENTRY),
    ]
}

pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    const JSON: &str = "pank/document.Json";
    const LIST: &str = "List(pank/document.Json)";
    schema::variants(module, "ModelId", &[("ModelId", &["String"])])?;
    schema::variants(module, "Effort", &[("Effort", &["String"])])?;
    schema::variants(
        module,
        "Request",
        &[(
            "Request",
            &[
                "model: ModelId",
                "effort: Effort",
                "instructions: String",
                "history: List(pank/document.Json)",
                "tools: pank/document.Json",
                "settings: pank/document.Json",
                "cache: pank/document.Json",
                "elapsed_seconds: Int",
            ],
        )],
    )?;
    schema::variants(
        module,
        "State",
        &[(
            "State",
            &[
                "tools: pank/document.Json",
                "items: List(pank/document.Json)",
                "usage: pank/document.Json",
                "tokens: pank/document.Json",
                "error: pank/document.Json",
                "rejection: pank/document.Json",
                "anchor: pank/document.Json",
                "results: List(pank/document.Json)",
                "waiting: List(pank/document.Json)",
            ],
        )],
    )?;
    schema::variants(
        module,
        "Interface",
        &[
            (
                "Http",
                &[
                    "endpoint: String",
                    "auth: Authentication",
                    "headers: List(Header)",
                    "session: List(String)",
                    "windows: List(Window)",
                    "status: String",
                ],
            ),
            ("Process", &[]),
            ("Acp", &[]),
            ("PollStatus", &["seconds: Int", "transport: Interface"]),
        ],
    )?;
    schema::variants(
        module,
        "Authentication",
        &[
            ("Anonymous", &[]),
            ("Chatgpt", &[]),
            ("Bearer", &["String"]),
            ("Key", &["String", "String"]),
        ],
    )?;
    schema::variants(module, "Header", &[("Header", &["String", "String"])])?;
    schema::variants(
        module,
        "Window",
        &[(
            "Window",
            &[
                "minutes: String",
                "used: String",
                "reset: String",
                "path: String",
            ],
        )],
    )?;
    schema::variants(
        module,
        "Model",
        &[(
            "Model",
            &["name: String", "context: Int", "levels: List(String)"],
        )],
    )?;
    schema::variants(
        module,
        "Event",
        &[
            ("Build", &["Request"]),
            ("Stream", &[JSON]),
            ("Normalize", &[JSON]),
            ("Parts", &[LIST]),
            (
                "Rejection",
                &["status: String", "body: pank/document.Json", "now: Int"],
            ),
            ("Status", &[JSON]),
            ("QuotaSlot", &["Int"]),
            ("Describe", &["base: String"]),
            ("AcpConfig", &[]),
            ("AcpUsage", &[JSON]),
            (
                "Launch",
                &["instructions: String", "tools: pank/document.Json"],
            ),
            ("Select", &["model: ModelId", "effort: Effort"]),
            ("Resume", &[JSON]),
            (
                "Input",
                &[
                    "restore: Bool",
                    "history: List(pank/document.Json)",
                    "note: pank/document.Json",
                    "completion: pank/document.Json",
                    "state: State",
                ],
            ),
            ("Line", &["raw: pank/document.Json", "state: State"]),
            ("Replay", &[JSON]),
            ("ToolOutput", &["id: String", "content: pank/document.Json"]),
            ("Invocation", &[JSON]),
            ("Entry", &[JSON]),
            (
                "ResultEntry",
                &[
                    "id: String",
                    "content: pank/document.Json",
                    "elapsed: Int",
                    "status: pank/document.Json",
                    "details: pank/document.Json",
                ],
            ),
        ],
    )?;
    schema::variants(
        module,
        "Reply",
        &[
            ("Body", &[JSON]),
            ("Text", &["String"]),
            ("Failure", &["String"]),
            ("Failed", &[JSON]),
            (
                "Completed",
                &[
                    "output: List(pank/document.Json)",
                    "usage: pank/document.Json",
                ],
            ),
            ("Limits", &[JSON]),
            ("Reasoning", &["Bool"]),
            ("Message", &[]),
            ("Ignore", &[]),
            ("Invalid", &["String"]),
            ("Item", &[JSON]),
            ("Content", &[JSON]),
            ("Rejected", &["String"]),
            ("Limited", &["String", JSON]),
            ("Short", &[]),
            ("Long", &[]),
            ("Untracked", &[]),
            ("Windows", &[LIST]),
            (
                "Profile",
                &[
                    "label: String",
                    "cache: Int",
                    "models: List(Model)",
                    "interface: Interface",
                ],
            ),
            ("Configuration", &[JSON]),
            ("Usage", &[JSON]),
            ("Launched", &[JSON, "State"]),
            ("Selection", &[JSON]),
            ("Arguments", &["List(String)"]),
            ("Lines", &[LIST, "State"]),
            ("Activity", &[JSON, "State"]),
            ("Record", &[JSON]),
            ("Call", &[JSON, JSON]),
            ("NoCall", &[]),
            ("Refused", &["message: String"]),
            ("Balance", &["String"]),
            ("Unavailable", &[]),
        ],
    )
}

fn items(xs: &[Json]) -> Result<Value, String> {
    let encoded = xs.iter().map(encode).collect::<Result<Vec<_>, _>>()?;
    let values = encoded.into_iter();
    let data = run::list(values, None);
    Ok(data)
}

fn selection(model: &domain::ModelId, effort: &str) -> [Value; 2] {
    let name = domain::model_name(model);
    [variant(0, [text(name)]), variant(0, [text(effort)])]
}

fn event(input: &Event) -> Result<Value, String> {
    let data = match input {
        Event::Build(b) => {
            let [model, effort] = selection(&b.model, &b.effort);
            let request = variant(
                0,
                [
                    model,
                    effort,
                    text(&b.instructions),
                    items(&b.history)?,
                    encode(&b.tools)?,
                    encode(&b.settings)?,
                    encode(&serde_json::json!(b.cache))?,
                    count(b.elapsed_seconds),
                ],
            );
            variant(0, [request])
        }
        Event::Stream(raw) => variant(1, [encode(raw)?]),
        Event::Normalize(raw) => variant(2, [encode(raw)?]),
        Event::Parts(xs) => variant(3, [items(xs)?]),
        Event::Rejection { status, body, now } => {
            variant(4, [text(status), encode(body)?, count(*now)])
        }
        Event::Status(raw) => variant(5, [encode(raw)?]),
        Event::QuotaSlot(minutes) => variant(6, [count(*minutes)]),
        Event::Describe(base) => variant(7, [text(base)]),
        Event::AcpConfig => variant(8, []),
        Event::AcpUsage(raw) => variant(9, [encode(raw)?]),
        Event::Launch {
            instructions,
            tools,
        } => variant(10, [text(instructions), encode(tools)?]),
        Event::Select { model, effort } => {
            let fields = selection(model, effort);
            variant(11, fields)
        }
        Event::Resume(session) => variant(12, [encode(session)?]),
        Event::Input {
            restore,
            history,
            note,
            completion,
            state,
        } => variant(
            13,
            [
                Value::Boolean(*restore),
                items(history)?,
                encode(note)?,
                encode(completion)?,
                process_state(state)?,
            ],
        ),
        Event::Line { raw, state } => variant(14, [encode(raw)?, process_state(state)?]),
        Event::Replay(x) => variant(15, [encode(x)?]),
        Event::ToolOutput { id, content } => variant(16, [text(id), encode(content)?]),
        Event::Invocation(x) => variant(17, [encode(x)?]),
        Event::Entry(x) => variant(18, [encode(x)?]),
        Event::ResultEntry {
            id,
            content,
            elapsed,
            status,
            details,
        } => variant(
            19,
            [
                text(id),
                encode(content)?,
                count(*elapsed),
                encode(status)?,
                encode(details)?,
            ],
        ),
    };
    Ok(data)
}

pub(super) fn handle(
    program: &run::Program,
    modules: &[Module],
    input: &Event,
) -> Result<Reply, String> {
    let data = event(input)?;
    let result = boundary::enter(program, modules, "handle", data)?;
    match record(&result)? {
        (0, [body]) => decode(body).map(Reply::Body),
        (1, [Value::Text(s)]) => {
            let value = s.to_string();
            let stream = Stream::Text(value);
            let reply = Reply::Stream(stream);
            Ok(reply)
        }
        (2, [Value::Text(s)]) => {
            let value = s.to_string();
            let stream = Stream::Failure(value);
            let reply = Reply::Stream(stream);
            Ok(reply)
        }
        (3, [response]) => decode(response).map(Stream::Failed).map(Reply::Stream),
        (4, [Value::List(xs), usage]) => {
            let output = run::items(xs).map(decode).collect::<Result<Vec<_>, _>>()?;
            let usage = decode(usage)?;
            let stream = Stream::Completed {
                output,
                usage: (!usage.is_null()).then_some(usage),
            };
            let reply = Reply::Stream(stream);
            Ok(reply)
        }
        (5, [limits]) => decode(limits).map(Stream::Limits).map(Reply::Stream),
        (6, [Value::Boolean(active)]) => {
            let stream = Stream::Reasoning(*active);
            let reply = Reply::Stream(stream);
            Ok(reply)
        }
        (7, []) => {
            let reply = Reply::Stream(Stream::Message);
            Ok(reply)
        }
        (8, []) => {
            let reply = Reply::Stream(Stream::Ignore);
            Ok(reply)
        }
        (9, [Value::Text(reason)]) => {
            let error = reason.to_string();
            Err(error)
        }
        (10, [data]) => decode(data).map(Reply::Item),
        (11, [data]) => decode(data).map(Reply::Content),
        (12, [Value::Text(s)]) => {
            let value = s.to_string();
            let reply = Reply::Rejected {
                message: value,
                limit: None,
            };
            Ok(reply)
        }
        (13, [Value::Text(s), reset]) => {
            let reset = {
                let raw = decode(reset)?;
                serde_json::from_value(raw)
            }
            .map_err(|error| error.to_string())?;
            let message = s.to_string();
            let reply = Reply::Rejected {
                message,
                limit: Some(Limit { resets_at: reset }),
            };
            Ok(reply)
        }
        (14, []) => {
            let reply = Reply::Slot(WindowSlot::Short);
            Ok(reply)
        }
        (15, []) => {
            let reply = Reply::Slot(WindowSlot::Long);
            Ok(reply)
        }
        (16, []) => {
            let reply = Reply::Slot(WindowSlot::Untracked);
            Ok(reply)
        }
        (17, [Value::List(xs)]) => run::items(xs)
            .map(decode)
            .collect::<Result<Vec<_>, _>>()
            .map(Reply::Windows),
        (18, [Value::Text(label), Value::Integer(cache), models, kind]) => {
            let profile = Profile {
                label: label.to_string(),
                cache: u32::try_from(*cache).map_err(|e| e.to_string())?,
                models: list(models, model)?,
                interface: interface(kind)?,
            };
            let data = Box::new(profile);
            let reply = Reply::Profile(data);
            Ok(reply)
        }
        (19, [config]) => decode(config).map(Reply::Configuration),
        (20, [usage]) => decode(usage).map(Reply::Usage),
        (21, [launch, s]) => {
            let data = decode(launch)?;
            let process = state(s)?;
            let reply = Reply::Launched(data, process);
            Ok(reply)
        }
        (22, [selection]) => decode(selection).map(Reply::Selection),
        (23, [args]) => list(args, string).map(Reply::Arguments),
        (24, [lines, s]) => {
            let data = list(lines, decode)?;
            let process = state(s)?;
            let reply = Reply::Lines(data, process);
            Ok(reply)
        }
        (25, [activity, s]) => {
            let data = decode(activity)?;
            let process = state(s)?;
            let reply = Reply::Activity(data, process);
            Ok(reply)
        }
        (26, [entry]) => decode(entry).map(Reply::Record),
        (27, [call, entry]) => {
            let raw = decode(call)?;
            let log = decode(entry)?;
            let call = Some((raw, log));
            let reply = Reply::Invocation(call);
            Ok(reply)
        }
        (28, []) => {
            let reply = Reply::Invocation(None);
            Ok(reply)
        }
        (29, [message]) => {
            let reply = Reply::Refused {
                message: string(message)?,
            };
            Ok(reply)
        }
        (30, [value]) => string(value).map(Reply::Balance),
        (31, []) => Ok(Reply::Unavailable),
        _ => {
            let reason = "Invalid provider reply".into();
            Err(reason)
        }
    }
}

pub(super) fn list<T>(
    value: &Value,
    read: fn(&Value) -> Result<T, String>,
) -> Result<Vec<T>, String> {
    let Value::List(xs) = value else {
        return {
            let reason = "Expected a list".into();
            Err(reason)
        };
    };
    run::items(xs).map(read).collect()
}
fn string(value: &Value) -> Result<String, String> {
    let Value::Text(s) = value else {
        return {
            let reason = "Expected a string".into();
            Err(reason)
        };
    };
    let value = s.to_string();
    Ok(value)
}
fn process_state(s: &State) -> Result<Value, String> {
    let value = variant(
        0,
        [
            encode(&s.tools)?,
            items(&s.items)?,
            encode(&s.usage)?,
            encode(&s.tokens)?,
            encode(&s.error)?,
            encode(&s.rejection)?,
            encode(&s.anchor)?,
            items(&s.results)?,
            items(&s.waiting)?,
        ],
    );
    Ok(value)
}
fn state(value: &Value) -> Result<Box<State>, String> {
    let (
        _,
        [
            tools,
            xs,
            usage,
            tokens,
            error,
            rejection,
            anchor,
            results,
            waiting,
        ],
    ) = record(value)?
    else {
        return {
            let reason = "Expected process state".into();
            Err(reason)
        };
    };
    let data = Box::new(State {
        tools: decode(tools)?,
        items: list(xs, decode)?,
        usage: decode(usage)?,
        tokens: decode(tokens)?,
        error: decode(error)?,
        rejection: decode(rejection)?,
        anchor: decode(anchor)?,
        results: list(results, decode)?,
        waiting: list(waiting, decode)?,
    });
    Ok(data)
}
fn model(value: &Value) -> Result<Model, String> {
    let (_, [name, Value::Integer(context), levels]) = record(value)? else {
        return {
            let reason = "Expected a model".into();
            Err(reason)
        };
    };
    Ok(Model {
        name: string(name)?,
        context: u32::try_from(*context).map_err(|e| e.to_string())?,
        levels: list(levels, string)?,
    })
}
pub(super) fn auth(value: &Value) -> Result<Authentication, String> {
    match record(value)? {
        (0, []) => Ok(Authentication::Anonymous),
        (1, []) => Ok(Authentication::Chatgpt),
        (2, [name]) => string(name).map(Authentication::Bearer),
        (3, [key, name]) => {
            let field = string(key)?;
            let env = string(name)?;
            let auth = Authentication::Key(field, env);
            Ok(auth)
        }
        _ => {
            let reason = "Invalid authentication".into();
            Err(reason)
        }
    }
}
pub(super) fn header(value: &Value) -> Result<(String, String), String> {
    let (_, [key, data]) = record(value)? else {
        return {
            let reason = "Expected a header".into();
            Err(reason)
        };
    };
    let pair = (string(key)?, string(data)?);
    Ok(pair)
}
fn window(value: &Value) -> Result<Window, String> {
    let (_, [minutes, used, reset, path]) = record(value)? else {
        return {
            let reason = "Expected a window".into();
            Err(reason)
        };
    };
    Ok(Window {
        headers: [string(minutes)?, string(used)?, string(reset)?],
        path: string(path)?,
    })
}
fn interface(value: &Value) -> Result<Interface, String> {
    let (transport, poll) = match record(value)? {
        (3, [Value::Integer(seconds), inner]) => {
            let raw = u32::try_from(*seconds).map_err(|e| e.to_string())?;
            let period = std::num::NonZeroU32::try_from(raw).map_err(|e| e.to_string())?;
            (record(inner)?, Some(period))
        }
        other => (other, None),
    };
    match transport {
        (0, [url, credentials, headers, session, windows, status]) => Ok(Interface::Http {
            endpoint: string(url)?,
            auth: auth(credentials)?,
            headers: list(headers, header)?,
            session: list(session, string)?,
            windows: list(windows, window)?,
            status: string(status)?,
            poll,
        }),
        (1, []) if poll.is_none() => Ok(Interface::Process),
        (2, []) if poll.is_none() => Ok(Interface::Acp),
        _ => {
            let reason = "Invalid provider interface".into();
            Err(reason)
        }
    }
}
