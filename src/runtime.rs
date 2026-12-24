use serde::Deserialize as _;
use serde_json::Value;
use steel::steel_vm::register_fn::RegisterFn as _;
use steel::{rvals::SteelVal, steel_vm::engine::Engine};

pub const ADAPTER: &str = include_str!("../extensions/adapter.scm");
pub const AGENT: &str = include_str!("../extensions/agent.scm");

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Invalid action from {0}")]
    Action(&'static str),
    #[error("Cannot load {0}")]
    Compile(&'static str),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Task(#[from] tokio::task::JoinError),
    #[error("Unknown subagent tool: {0}")]
    Tool(String),
}

pub enum Event {
    Completed { response: Response },
    Delta { delta: String },
    Failed { response: Value },
    Failure { message: String },
    Limits { rate_limits: Value },
    Metadata,
}

#[derive(serde::Deserialize)]
pub struct Response {
    pub output: Vec<Value>,
    pub usage: Option<Value>,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum ResponseAction {
    Complete,
    Error,
    Failed,
    Ignore,
    Limits,
    Text,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Round {
    Continue,
    Finish,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Transport {
    Session,
    SessionRefresh,
    Stateless,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Slot {
    Ignore,
    Long,
    Short,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Schedule {
    First,
    Last,
    Steer,
}

pub type Action = (
    String,
    usize,
    tokio::sync::oneshot::Sender<Result<String, String>>,
);

pub struct Requests {
    pub limit: usize,
    pub sender: tokio::sync::mpsc::Sender<Action>,
}

pub struct Delegation {
    pub roles: Vec<String>,
    pub sender: tokio::sync::mpsc::Sender<Action>,
}

pub struct Adapter {
    engine: Engine,
}

pub struct Runtime {
    adapter: Engine,
    agent: Engine,
    delegation: Option<(String, Requests)>,
    tools: crate::tools::Registry,
}
#[must_use]
pub fn channel<'runtime>(runtime: &'runtime Runtime, name: &str) -> Option<&'runtime Requests> {
    let (tool, sender) = runtime.delegation.as_ref()?;
    (tool == name).then_some(sender)
}
pub fn restrict(
    runtime: &mut Runtime,
    names: &std::collections::BTreeSet<String>,
) -> Result<(), Error> {
    let tools = &mut runtime.tools;
    for name in names {
        if !tools.actions.contains_key(name) {
            let key = name.clone();
            let error = Error::Tool(key);
            return Err(error);
        }
    }
    tools.actions.retain(|name, _| names.contains(name));
    let invalid = Error::Action("tool-registry");
    let definitions = tools.definitions.as_array_mut().ok_or(invalid)?;
    definitions.retain(|schema| {
        schema
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| names.contains(name))
    });
    Ok(())
}

pub fn delegate(runtime: &mut Runtime, delegation: Delegation) -> Result<(), Error> {
    let roles = serde_json::to_string(&delegation.roles)?;
    let text = call(&mut runtime.agent, "delegation-schema", vec![roles])?;
    let schema: Value = serde_json::from_str(&text)?;
    let invalid = Error::Action("delegation-schema");
    let name = schema
        .get("name")
        .and_then(Value::as_str)
        .ok_or(invalid)?
        .to_owned();
    let registry = Error::Action("tool-registry");
    let definitions = runtime.tools.definitions.as_array_mut().ok_or(registry)?;
    let missing = Error::Action("delegation-schema message maxLength");
    let limit = schema
        .pointer("/parameters/properties/message/maxLength")
        .ok_or(missing)?;
    let requests = Requests {
        limit: usize::deserialize(limit)?,
        sender: delegation.sender,
    };
    definitions.push(schema);
    runtime.delegation = Some((name, requests));
    Ok(())
}

#[must_use]
pub fn capability<'runtime>(
    runtime: &'runtime Runtime,
    name: &str,
) -> Option<&'runtime crate::tools::Capability> {
    runtime.tools.actions.get(name)
}

async fn load(
    directory: Option<&std::path::Path>,
    name: &'static str,
    bundled: &'static str,
) -> Result<Engine, Error> {
    let mut scripts = vec![crate::config::embedded(bundled)];
    if let Some(root) = directory {
        let path = root.join(name);
        let sources = crate::config::source(&path).await?;
        let overrides = crate::config::overrides(sources, bundled);
        scripts.extend(overrides);
    }
    tokio::task::spawn_blocking(move || {
        let mut engine = Engine::new();
        register_json(&mut engine);
        for script in scripts {
            let Ok(()) = crate::config::evaluate(&mut engine, script) else {
                let failure = Error::Compile(name);
                return Err(failure);
            };
        }
        Ok(engine)
    })
    .await?
}

pub async fn adapter_policy(directory: Option<&std::path::Path>) -> Result<Adapter, Error> {
    let engine = load(directory, "adapter.scm", ADAPTER).await?;
    Ok(Adapter { engine })
}

pub fn register_json(engine: &mut Engine) {
    engine.register_fn("json-fields?", |raw: String, fields: String| {
        let mut names = fields
            .split_whitespace()
            .collect::<std::collections::BTreeSet<_>>();
        let Ok(Value::Object(_)) = serde_json::from_str(&raw) else {
            return false;
        };
        let mut rest = raw.trim();
        while !names.is_empty() {
            let Some(entry) = rest.strip_prefix(['{', ',']) else {
                return false;
            };
            let mut keys = serde_json::Deserializer::from_str(entry).into_iter::<String>();
            let Some(Ok(key)) = keys.next() else {
                return false;
            };
            let name = key.as_str();
            if !names.remove(name) {
                return false;
            }
            let offset = keys.byte_offset();
            let Some(after_key) = entry.get(offset..) else {
                return false;
            };
            let Some(value) = after_key.trim_start().strip_prefix(':') else {
                return false;
            };
            let mut values =
                serde_json::Deserializer::from_str(value).into_iter::<serde::de::IgnoredAny>();
            let Some(Ok(_)) = values.next() else {
                return false;
            };
            let value_end = values.byte_offset();
            let Some(after_value) = value.get(value_end..) else {
                return false;
            };
            rest = after_value.trim_start();
        }
        rest == "}"
    });
    engine.register_fn("json-string", |text: String| {
        Value::String(text).to_string()
    });
    engine.register_fn("json-text", |raw: String| {
        serde_json::from_str::<String>(&raw).map_err(|error| error.to_string())
    });
    engine.register_fn(
        "json-at",
        |json: String, path: String| match serde_json::from_str::<Value>(&json) {
            Ok(parsed) => parsed
                .pointer(&path)
                .map_or(Value::Null, Value::clone)
                .to_string(),
            Err(error) => {
                tracing::error!(%error);
                error.to_string()
            }
        },
    );
}

pub async fn runtime(directory: Option<&std::path::Path>) -> Result<Runtime, Error> {
    let adapter = load(directory, "adapter.scm", ADAPTER).await?;
    let agent = load(directory, "agent.scm", AGENT).await?;
    let path = directory.map(|root| root.join("tools.scm"));
    let file = path.as_deref();
    let tools = crate::tools::registry(file).await.map_err(|error| {
        tracing::error!(%error);
        Error::Action("tool-registry")
    })?;
    Ok(Runtime {
        delegation: None,
        adapter,
        agent,
        tools,
    })
}

fn call(engine: &mut Engine, name: &'static str, args: Vec<String>) -> Result<String, Error> {
    let values = args
        .into_iter()
        .map(|text| {
            let value = text.into();
            SteelVal::StringV(value)
        })
        .collect();
    let result = engine.call_function_by_name_with_args(name, values);
    let Ok(SteelVal::StringV(text)) = result else {
        let failure = Error::Action(name);
        return Err(failure);
    };
    let output = text.to_string();
    Ok(output)
}

pub fn transport(
    runtime: &mut Runtime,
    provider: &crate::provider::Provider,
) -> Result<(bool, bool), Error> {
    let backend = match provider.backend {
        crate::provider::Backend::Codex => "codex",
        crate::provider::Backend::OpenAi => "openai",
    };
    let name = backend.to_owned();
    let args = vec![name];
    let action = call(&mut runtime.adapter, "transport", args)?;
    let policy: Transport = clap::ValueEnum::from_str(&action, false).map_err(|reason| {
        tracing::error!(%reason);
        Error::Action("transport")
    })?;
    match policy {
        Transport::SessionRefresh => Ok((true, true)),
        Transport::Session => Ok((true, false)),
        Transport::Stateless => Ok((false, false)),
    }
}

pub fn body(
    runtime: &mut Runtime,
    provider: &crate::provider::Provider,
    instructions: &str,
    input: String,
    key: Option<&str>,
) -> Result<Value, Error> {
    let model = serde_json::to_string(&provider.model)?;
    let level = crate::provider::thinking_text(&provider.effort);
    let effort = serde_json::to_string(level)?;
    let prompt = serde_json::to_string(instructions)?;
    let definitions = runtime.tools.definitions.to_string();
    let cache = serde_json::to_string(&key)?;
    let args = vec![model, effort, prompt, input, definitions, cache];
    let result = call(&mut runtime.adapter, "request-body", args)?;
    let body = serde_json::from_str(&result)?;
    Ok(body)
}

pub fn event(runtime: &mut Runtime, data: &str) -> Result<Event, Error> {
    let mut raw: Value = serde_json::from_str(data)?;
    let args = vec![data.to_owned()];
    let encoded = call(&mut runtime.adapter, "event-kind", args)?;
    let kind = serde_json::from_str(&encoded)?;
    let route_args = vec![kind];
    let route = call(&mut runtime.adapter, "response-event", route_args)?;
    let (label, path) = match route.split_once(' ') {
        Some(parts) => parts,
        None => (route.as_str(), ""),
    };
    let action: ResponseAction = clap::ValueEnum::from_str(label, false).map_err(|reason| {
        tracing::error!(%reason);
        Error::Action("response-event")
    })?;
    if matches!(action, ResponseAction::Ignore) {
        return Ok(Event::Metadata);
    }
    if path.is_empty() {
        let reason = Error::Action("response-event");
        return Err(reason);
    }
    let payload = raw.pointer_mut(path).map_or(Value::Null, Value::take);
    let event = match action {
        ResponseAction::Text => Event::Delta {
            delta: serde_json::from_value(payload)?,
        },
        ResponseAction::Complete => Event::Completed {
            response: normalize(runtime, "normalize-complete", &payload)?,
        },
        ResponseAction::Failed => Event::Failed { response: payload },
        ResponseAction::Error => Event::Failure {
            message: serde_json::from_value(payload)?,
        },
        ResponseAction::Limits => Event::Limits {
            rate_limits: normalize(runtime, "normalize-limits", &payload)?,
        },
        ResponseAction::Ignore => Event::Metadata,
    };
    Ok(event)
}

pub fn adapter<T>(runtime: &mut Runtime, name: &'static str, args: Vec<String>) -> Result<T, Error>
where
    T: serde::de::DeserializeOwned,
{
    query_engine(&mut runtime.adapter, name, args)
}

pub fn query<T>(adapter: &mut Adapter, name: &'static str, args: Vec<String>) -> Result<T, Error>
where
    T: serde::de::DeserializeOwned,
{
    query_engine(&mut adapter.engine, name, args)
}

fn query_engine<T>(engine: &mut Engine, name: &'static str, args: Vec<String>) -> Result<T, Error>
where
    T: serde::de::DeserializeOwned,
{
    let json = call(engine, name, args)?;
    let value = serde_json::from_str(&json)?;
    Ok(value)
}

pub fn normalize<T>(runtime: &mut Runtime, name: &'static str, payload: &Value) -> Result<T, Error>
where
    T: serde::de::DeserializeOwned,
{
    let args = vec![payload.to_string()];
    adapter(runtime, name, args)
}

pub fn slot(runtime: &mut Runtime, minutes: u32) -> Result<Slot, Error> {
    slot_engine(&mut runtime.adapter, minutes)
}

pub fn window_slot(adapter: &mut Adapter, minutes: u32) -> Result<Slot, Error> {
    slot_engine(&mut adapter.engine, minutes)
}

fn slot_engine(engine: &mut Engine, minutes: u32) -> Result<Slot, Error> {
    let args = vec![minutes.to_string()];
    let action = call(engine, "quota-slot", args)?;
    clap::ValueEnum::from_str(&action, false).map_err(|reason| {
        tracing::error!(%reason);
        Error::Action("quota-slot")
    })
}

pub fn instructions(runtime: &mut Runtime, omitted: String, prompt: &str) -> Result<String, Error> {
    let args = vec![omitted, prompt.to_owned()];
    call(&mut runtime.agent, "agent-instructions", args)
}

pub fn job_request(
    runtime: &mut Runtime,
    arguments: String,
    running: usize,
) -> Result<String, Error> {
    let args = vec![arguments, running.to_string()];
    call(&mut runtime.agent, "job-request", args)
}

pub fn job_notice(runtime: &mut Runtime, report: &str) -> Result<String, Error> {
    let args = vec![report.to_owned()];
    call(&mut runtime.agent, "job-notice", args)
}

pub fn schedule(runtime: &mut Runtime, calls: usize, messages: usize) -> Result<Schedule, Error> {
    let args = vec![calls.to_string(), messages.to_string()];
    let action = call(&mut runtime.agent, "schedule", args)?;
    clap::ValueEnum::from_str(&action, false).map_err(|reason| {
        tracing::error!(%reason);
        Error::Action("schedule")
    })
}

pub fn round_action(runtime: &mut Runtime, calls: usize, messages: usize) -> Result<Round, Error> {
    let args = vec![calls.to_string(), messages.to_string()];
    let action = call(&mut runtime.agent, "after-round", args)?;
    clap::ValueEnum::from_str(&action, false).map_err(|reason| {
        tracing::error!(%reason);
        Error::Action("after-round")
    })
}
