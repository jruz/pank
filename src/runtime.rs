use crate::{
    acp,
    capabilities::api,
    config, delegation, diagnostics,
    events::Offer,
    modules::{self, Extension},
    process,
    provider::{self, Provider},
    tools,
    transport::Transport,
    watchdog,
};
use serde_json::Value;
use std::{borrow::Cow, collections::BTreeSet};
use steel::{rvals::SteelVal, steel_vm::engine::Engine};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Invalid action from {0}")]
    Action(&'static str),
    #[error("Cannot load {name}: {reason}")]
    Compile { name: &'static str, reason: String },
    #[error(transparent)]
    Delegation(#[from] delegation::Invalid),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("{name}: {reason}")]
    Script { name: String, reason: String },
    #[error("{name}: {reason}")]
    Stopped {
        name: &'static str,
        reason: watchdog::Error,
    },
    #[error("Invalid {kind} event: expected {expected} at {field}, got {actual}")]
    StreamField {
        kind: &'static str,
        field: String,
        expected: &'static str,
        actual: &'static str,
    },
    #[error("Unknown subagent tool: {0}")]
    Tool(String),
}

pub enum Event {
    Completed { response: Response },
    Delta { delta: String },
    Failed { response: Value },
    Failure { message: String },
    Limits { rate_limits: Value },
    Message,
    Metadata,
    Reasoning(bool),
}

#[derive(Clone, Copy, Debug, serde::Deserialize)]
pub struct UsageLimit {
    pub resets_at: Option<u64>,
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Activity {
    Calls {
        output: Vec<Value>,
        usage: Option<Value>,
    },
    Failed {
        limit: Option<UsageLimit>,
        message: String,
        settled: bool,
    },
    Finished {
        output: Vec<Value>,
        session: Value,
        usage: Option<Value>,
    },
    Ignore,
    Limits {
        windows: Vec<Value>,
    },
    Message,
    Ready,
    Reasoning {
        active: bool,
    },
    Reply {
        input: Vec<String>,
    },
    Started,
    Text {
        delta: String,
    },
    ToolFailed {
        call: String,
        output: String,
    },
    ToolFinished {
        call: String,
        output: String,
    },
    ToolLabel {
        call: String,
        label: String,
    },
    ToolStarted {
        arguments: String,
        call: String,
        name: String,
    },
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
    Message,
    Reasoning,
    Settled,
    Text,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Round {
    Continue,
    Finish,
}

#[derive(serde::Deserialize)]
pub struct Quota {
    pub headers: Vec<[String; 3]>,
    pub paths: Vec<String>,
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

pub enum Action {
    Roster {
        reply: tokio::sync::oneshot::Sender<Vec<Value>>,
    },
    Tool {
        reply: tokio::sync::oneshot::Sender<Result<String, String>>,
        request: delegation::Request,
    },
}

#[derive(serde::Deserialize)]
struct DelegationSchema {
    limit: usize,
    tools: Vec<Value>,
}

struct Requests {
    limit: usize,
    names: BTreeSet<String>,
    sender: tokio::sync::mpsc::Sender<Action>,
}

#[derive(Clone)]
pub struct Delegation {
    pub roles: Vec<String>,
    pub sender: tokio::sync::mpsc::Sender<Action>,
}

pub struct Adapter {
    engine: Engine,
}

pub struct Runtime {
    adapter: Adapter,
    agent: Engine,
    delegation: Option<Requests>,
    tools: tools::Registry,
}

struct DelegationTool(String);

pub struct Route<'runtime> {
    agent: &'runtime mut Engine,
    arguments: &'runtime str,
    name: DelegationTool,
    requests: &'runtime Requests,
}

#[must_use]
pub fn route<'runtime>(
    runtime: &'runtime mut Runtime,
    name: &str,
    arguments: &'runtime str,
) -> Option<Route<'runtime>> {
    let requests = runtime.delegation.as_ref()?;
    let registered = requests.names.get(name)?.clone();
    let tool = DelegationTool(registered);
    let route = Route {
        agent: &mut runtime.agent,
        arguments,
        name: tool,
        requests,
    };
    Some(route)
}

#[must_use]
pub fn delegates(runtime: &Runtime) -> Option<&tokio::sync::mpsc::Sender<Action>> {
    runtime.delegation.as_ref().map(|requests| &requests.sender)
}

fn known(tools: &tools::Registry, name: &str) -> bool {
    tools.actions.contains_key(name)
        || tools.unavailable.contains(name)
        || tools.missing.iter().any(|prefix| name.starts_with(prefix))
}

pub async fn phase(
    directory: &std::path::Path,
    number: std::num::NonZeroU32,
) -> Result<String, Error> {
    let path = Some(directory);
    let mut engine = load(path, Extension::Agent).await?;
    call(&mut engine, "phase-assignment", vec![number.to_string()])
}

fn expand(runtime: &mut Runtime, names: &BTreeSet<String>) -> Result<BTreeSet<String>, Error> {
    let encoded = serde_json::to_string(names)?;
    let expanded = call(&mut runtime.agent, "role-tools", vec![encoded])?;
    let values: BTreeSet<String> = serde_json::from_str(&expanded)?;
    for name in &values {
        let delegated = runtime
            .delegation
            .as_ref()
            .is_some_and(|requests| requests.names.contains(name));
        if !known(&runtime.tools, name) && !delegated {
            let key = name.clone();
            let error = Error::Tool(key);
            return Err(error);
        }
    }
    Ok(values)
}

pub fn select_tools(
    runtime: &mut Runtime,
    names: Option<&BTreeSet<String>>,
    recall: bool,
    fresh: bool,
    options: &crate::config::Options,
) -> Result<(), Error> {
    let exact = options.no_tools || !options.tools.is_empty();
    let mut allowed = if exact {
        let requested = options.tools.iter().cloned().collect();
        expand(runtime, &requested)?
    } else if let Some(selected) = names {
        expand(runtime, selected)?
    } else {
        let mut available: BTreeSet<String> = runtime.tools.actions.keys().cloned().collect();
        if let Some(requests) = &runtime.delegation {
            let delegation = requests.names.iter().cloned();
            available.extend(delegation);
        }
        available
    };
    if recall && !exact {
        for (name, capability) in &runtime.tools.actions {
            if matches!(capability, tools::Capability::Sessions(tools::Query::Read)) {
                let key = name.clone();
                allowed.insert(key);
            }
        }
    }
    if !fresh {
        allowed.retain(|name| {
            !matches!(
                runtime.tools.actions.get(name),
                Some(tools::Capability::Compact)
            )
        });
    }
    if !options.exclude_tools.is_empty() {
        let excluded = options.exclude_tools.iter().cloned().collect();
        let removed = expand(runtime, &excluded)?;
        allowed.retain(|name| !removed.contains(name));
    }
    if let Some(requests) = &mut runtime.delegation {
        requests.names.retain(|name| allowed.contains(name));
        if requests.names.is_empty() {
            runtime.delegation = None;
        }
    }
    let tools = &mut runtime.tools;
    tools.actions.retain(|name, _| allowed.contains(name));
    let invalid = Error::Action("tool-registry");
    let definitions = tools.definitions.as_array_mut().ok_or(invalid)?;
    definitions.retain(|schema| {
        schema
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| allowed.contains(name))
    });
    Ok(())
}

pub fn extend(runtime: &mut Runtime, offers: Vec<Offer>) -> Result<(), Error> {
    let invalid = Error::Action("tool-registry");
    let registry = &mut runtime.tools;
    let definitions = registry.definitions.as_array_mut().ok_or(invalid)?;
    for offer in offers {
        let (name, definition) = match offer {
            Offer::Hidden(name) => {
                registry.unavailable.insert(name);
                continue;
            }
            Offer::Missing { prefix } => {
                registry.missing.push(prefix);
                continue;
            }
            Offer::Tool { definition, name } => (name, definition),
        };
        definitions.retain(|schema| {
            let existing = schema.get("name").and_then(Value::as_str);
            existing.is_none_or(|known| known != name)
        });
        definitions.push(definition);
        registry.actions.insert(name, tools::Capability::Extension);
    }
    Ok(())
}

pub fn delegate(runtime: &mut Runtime, delegation: Delegation) -> Result<(), Error> {
    let roles = serde_json::to_string(&delegation.roles)?;
    let text = call(&mut runtime.agent, "delegation-schema", vec![roles])?;
    let schema: DelegationSchema = serde_json::from_str(&text)?;
    let mut names = BTreeSet::new();
    for tool in &schema.tools {
        let invalid = Error::Action("delegation-schema");
        let name = tool
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
            .ok_or(invalid)?;
        let key = name.to_owned();
        if known(&runtime.tools, name) || !names.insert(key) {
            let duplicate = Error::Action("duplicate delegation tool");
            return Err(duplicate);
        }
    }
    let registry = Error::Action("tool-registry");
    let definitions = runtime.tools.definitions.as_array_mut().ok_or(registry)?;
    definitions.extend(schema.tools);
    runtime.delegation = Some(Requests {
        limit: schema.limit,
        names,
        sender: delegation.sender,
    });
    Ok(())
}

#[must_use]
pub fn script_tools(runtime: &Runtime) -> Vec<crate::javascript::Tool> {
    nested_tools(runtime)
        .map(|(name, _, schema)| crate::script_catalog::describe(name, schema))
        .collect()
}

pub fn nested_tools(runtime: &Runtime) -> impl Iterator<Item = (&str, tools::Capability, &Value)> {
    use tools::Capability;
    let definitions = runtime.tools.definitions.as_array();
    definitions.into_iter().flatten().filter_map(|schema| {
        let name = schema.get("name")?.as_str()?;
        let action = runtime.tools.actions.get(name)?;
        match action {
            Capability::Compact | Capability::Codemode => None,
            Capability::Read
            | Capability::Search(_)
            | Capability::Shell
            | Capability::Scheme
            | Capability::Edit(_)
            | Capability::Write
            | Capability::Preview
            | Capability::Usage
            | Capability::Extension
            | Capability::Jobs
            | Capability::Sessions(_) => Some((name, *action, schema)),
        }
    })
}

#[must_use]
pub fn capability<'runtime>(
    runtime: &'runtime Runtime,
    name: &str,
) -> Option<&'runtime tools::Capability> {
    runtime.tools.actions.get(name)
}

async fn compile(name: &'static str, scripts: Vec<config::Script>) -> Result<Engine, Error> {
    let mut engine = Engine::new();
    let control = engine.get_thread_state_controller();
    let work = move || {
        api::prepare(&mut engine)?;
        for script in scripts {
            config::evaluate(&mut engine, script).map_err(|error| {
                let reason = error.to_string();
                Error::Compile { name, reason }
            })?;
        }
        Ok(engine)
    };
    watchdog::run(control, work)
        .await
        .map_err(|reason| Error::Stopped { name, reason })?
}

async fn load(directory: Option<&std::path::Path>, extension: Extension) -> Result<Engine, Error> {
    let name = modules::file(extension);
    let scripts = match directory {
        Some(root) => modules::scripts(extension, root).await?,
        None => modules::bundled(extension),
    };
    compile(name, scripts).await
}

pub async fn adapter_policy(directory: Option<&std::path::Path>) -> Result<Adapter, Error> {
    let engine = load(directory, Extension::Providers).await?;
    Ok(Adapter { engine })
}

pub async fn runtime(
    directory: Option<&std::path::Path>,
    strategy: crate::edit::Strategy,
) -> Result<Runtime, Error> {
    let adapter = adapter_policy(directory).await?;
    let agent = load(directory, Extension::Agent).await?;
    let path = directory.map(|root| root.join("tools.scm"));
    let file = path.as_deref();
    let registry = match strategy {
        crate::edit::Strategy::Exact => tools::registry(file).await,
    };
    let tools = registry.map_err(|error| {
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
    let result = engine
        .call_function_by_name_with_args(name, values)
        .map_err(|error| {
            diagnostics::script(name, None, &error);
            Error::Script {
                name: name.to_owned(),
                reason: error.to_string(),
            }
        })?;
    let SteelVal::StringV(text) = result else {
        let failure = Error::Action(name);
        return Err(failure);
    };
    let output = text.to_string();
    Ok(output)
}

#[must_use]
pub fn definitions(runtime: &Runtime) -> &Value {
    &runtime.tools.definitions
}

#[must_use]
pub fn policy(runtime: &mut Runtime) -> &mut Adapter {
    &mut runtime.adapter
}

fn operation(
    adapter: &mut Adapter,
    provider: &Provider,
    name: &'static str,
    args: Vec<String>,
) -> Result<String, Error> {
    let mut values = vec![provider.name.clone(), name.to_owned()];
    values.extend(args);
    let span = tracing::error_span!("provider", hook = name);
    let result = span.in_scope(|| call(&mut adapter.engine, "provider-call", values));
    result.map_err(|error| {
        if matches!(error, Error::Action(_)) {
            return Error::Action(name);
        }
        error
    })
}

pub fn translate<T>(
    adapter: &mut Adapter,
    provider: &Provider,
    name: &'static str,
    payload: String,
) -> Result<T, Error>
where
    T: serde::de::DeserializeOwned,
{
    let json = operation(adapter, provider, name, vec![payload])?;
    let value = serde_json::from_str(&json)?;
    Ok(value)
}

pub fn provide<T>(
    runtime: &mut Runtime,
    provider: &Provider,
    name: &'static str,
    args: Vec<String>,
) -> Result<T, Error>
where
    T: serde::de::DeserializeOwned,
{
    let json = operation(&mut runtime.adapter, provider, name, args)?;
    let value = serde_json::from_str(&json)?;
    Ok(value)
}

pub fn is_process(runtime: &mut Runtime, provider: &Provider) -> Result<bool, Error> {
    let args = vec![provider.name.clone()];
    adapter(runtime, "provider-process", args)
}

pub fn is_acp(runtime: &mut Runtime, provider: &Provider) -> Result<bool, Error> {
    let args = vec![provider.name.clone()];
    adapter(runtime, "provider-acp", args)
}

pub fn acp_config(runtime: &mut Runtime, provider: &Provider) -> Result<acp::Config, Error> {
    let args = Vec::new();
    provide(runtime, provider, "acp-config", args)
}

pub async fn acp_mcp_servers(
    directory: Option<&std::path::Path>,
) -> Result<Vec<acp::McpServer>, Error> {
    let mut engine = load(directory, Extension::Config).await?;
    let args = Vec::new();
    let json = call(&mut engine, "declared-acp-mcp-servers", args)?;
    let servers = serde_json::from_str(&json)?;
    Ok(servers)
}

pub fn label(runtime: &mut Runtime, provider: &Provider) -> Result<String, Error> {
    let name = provider.name.clone();
    call(&mut runtime.adapter.engine, "provider-label", vec![name])
}

pub fn launch(
    runtime: &mut Runtime,
    provider: &Provider,
    instructions: &str,
) -> Result<process::Launch, Error> {
    let prompt = serde_json::to_string(instructions)?;
    let definitions = runtime.tools.definitions.to_string();
    let args = vec![prompt, definitions];
    provide(runtime, provider, "process-launch", args)
}

pub fn activity(
    runtime: &mut Runtime,
    provider: &Provider,
    line: String,
) -> Result<Activity, Error> {
    let args = vec![line];
    provide(runtime, provider, "process-event", args)
}

pub fn replay<'input>(
    runtime: &mut Runtime,
    provider: &Provider,
    items: Vec<&'input Value>,
) -> Result<Vec<Cow<'input, Value>>, Error> {
    items
        .into_iter()
        .map(|item| {
            let mut wire = if item.get("type").and_then(Value::as_str) == Some("tool_result") {
                let replay = normalize(runtime, "session-replay", item)?;
                Cow::Owned(replay)
            } else {
                Cow::Borrowed(item)
            };
            if let Some(parts) = wire.get("output").filter(|output| output.is_array()) {
                let args = vec![provider.name.clone(), parts.to_string()];
                let output: Value = adapter(runtime, "provider-tool-parts", args)?;
                wire.to_mut()["output"] = output;
            }
            Ok(wire)
        })
        .collect()
}

pub fn transport(adapter: &mut Adapter, provider: &Provider) -> Result<Transport, Error> {
    let args = vec![provider.name.clone()];
    query(adapter, "provider-transport", args)
}

pub fn quota(adapter: &mut Adapter, provider: &Provider) -> Result<Quota, Error> {
    let args = vec![provider.name.clone()];
    query(adapter, "provider-quota", args)
}

pub fn body(
    runtime: &mut Runtime,
    provider: &Provider,
    instructions: &str,
    input: String,
    key: Option<&str>,
) -> Result<Value, Error> {
    let model = serde_json::to_string(&provider.model)?;
    let level = provider::thinking_text(&provider.effort);
    let effort = serde_json::to_string(level)?;
    let prompt = serde_json::to_string(instructions)?;
    let definitions = runtime.tools.definitions.to_string();
    let cache = serde_json::to_string(&key)?;
    let settings = serde_json::to_string(&provider.settings)?;
    let args = vec![
        provider.name.clone(),
        settings,
        model,
        effort,
        prompt,
        input,
        definitions,
        cache,
    ];
    let result = call(&mut runtime.adapter.engine, "provider-request", args)?;
    let body = serde_json::from_str(&result)?;
    Ok(body)
}

#[must_use]
pub fn transcript_reader(runtime: &Runtime) -> Option<&str> {
    runtime.tools.actions.iter().find_map(|(name, action)| {
        let name = name.as_str();
        matches!(action, tools::Capability::Sessions(tools::Query::Read)).then_some(name)
    })
}

fn invalid_field(
    kind: &'static str,
    field: &str,
    expected: &'static str,
    actual: &'static str,
) -> Error {
    tracing::error!(
        event = "invalid_stream_field",
        kind,
        field,
        expected,
        actual
    );
    Error::StreamField {
        kind,
        field: field.to_owned(),
        expected,
        actual,
    }
}

fn event_string(kind: &'static str, field: &str, value: Value) -> Result<String, Error> {
    let actual = match value {
        Value::String(text) => return Ok(text),
        Value::Array(_) => "array",
        Value::Object(_) => "object",
        Value::Number(_) => "number",
        Value::Bool(_) => "boolean",
        Value::Null => "null",
    };
    let error = invalid_field(kind, field, "string", actual);
    Err(error)
}

pub fn event(adapter: &mut Adapter, provider: &Provider, data: &str) -> Result<Event, Error> {
    let mut raw: Value = serde_json::from_str(data)?;
    let args = vec![data.to_owned()];
    let encoded = operation(adapter, provider, "event-kind", args)?;
    let decoded = serde_json::from_str(&encoded)?;
    let kind = event_string("response", "event-kind", decoded)?;
    let route_args = vec![kind];
    let route = operation(adapter, provider, "response-event", route_args)?;
    let (label, path) = match route.split_once(' ') {
        Some(parts) => parts,
        None => (route.as_str(), ""),
    };
    let action: ResponseAction = clap::ValueEnum::from_str(label, false).map_err(|reason| {
        tracing::error!(%reason);
        Error::Action("response-event")
    })?;
    if path.is_empty()
        && !matches!(
            action,
            ResponseAction::Ignore
                | ResponseAction::Message
                | ResponseAction::Reasoning
                | ResponseAction::Settled
        )
    {
        let reason = Error::Action("response-event");
        return Err(reason);
    }
    let payload = raw.pointer_mut(path).map(Value::take).ok_or_else(|| {
        if matches!(action, ResponseAction::Text) {
            return invalid_field("text", path, "string", "missing");
        }
        if matches!(action, ResponseAction::Error) {
            return invalid_field("error", path, "string", "missing");
        }
        invalid_field("response", path, "value", "missing")
    })?;
    let event = match action {
        ResponseAction::Text => Event::Delta {
            delta: event_string("text", path, payload)?,
        },
        ResponseAction::Error => Event::Failure {
            message: event_string("error", path, payload)?,
        },
        ResponseAction::Complete => {
            let content = payload.to_string();
            let response = translate(adapter, provider, "normalize-complete", content)?;
            Event::Completed { response }
        }
        ResponseAction::Failed => Event::Failed { response: payload },
        ResponseAction::Limits => {
            let content = payload.to_string();
            let rate_limits = translate(adapter, provider, "normalize-limits", content)?;
            Event::Limits { rate_limits }
        }
        ResponseAction::Reasoning => Event::Reasoning(true),
        ResponseAction::Settled => Event::Reasoning(false),
        ResponseAction::Message => Event::Message,
        ResponseAction::Ignore => Event::Metadata,
    };
    Ok(event)
}

pub fn adapter<T>(runtime: &mut Runtime, name: &'static str, args: Vec<String>) -> Result<T, Error>
where
    T: serde::de::DeserializeOwned,
{
    query(&mut runtime.adapter, name, args)
}

pub fn query<T>(adapter: &mut Adapter, name: &'static str, args: Vec<String>) -> Result<T, Error>
where
    T: serde::de::DeserializeOwned,
{
    let json = call(&mut adapter.engine, name, args)?;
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

pub fn slot(adapter: &mut Adapter, provider: &Provider, minutes: u32) -> Result<Slot, Error> {
    let args = vec![minutes.to_string()];
    let action = operation(adapter, provider, "quota-slot", args)?;
    clap::ValueEnum::from_str(&action, false).map_err(|reason| {
        tracing::error!(%reason);
        Error::Action("quota-slot")
    })
}

pub fn instructions(runtime: &mut Runtime, omitted: String, prompt: &str) -> Result<String, Error> {
    let args = vec![omitted, prompt.to_owned()];
    call(&mut runtime.agent, "agent-instructions", args)
}

pub async fn delegation_request(route: &mut Route<'_>) -> Result<delegation::Request, Error> {
    let args = vec![route.name.0.clone(), route.arguments.to_owned()];
    let raw = call(route.agent, "delegation-request", args)?;
    if raw.is_empty() {
        let invalid = Error::Action("delegation-request");
        return Err(invalid);
    }
    let request = delegation::request(&raw, route.requests.limit).await?;
    Ok(request)
}

pub async fn send(
    route: &mut Route<'_>,
    action: Action,
) -> Result<(), tokio::sync::mpsc::error::SendError<Action>> {
    route.requests.sender.send(action).await
}

pub fn delegation_result(route: Route<'_>, response: String) -> Result<String, Error> {
    let args = vec![route.name.0, response, route.arguments.to_owned()];
    call(route.agent, "delegation-result", args)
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
