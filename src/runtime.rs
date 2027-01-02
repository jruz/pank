use crate::providers;
use crate::providers::Adapter;
use crate::{
    acp, delegation,
    events::Offer,
    process,
    provider::{self, Provider},
    tool_policy, tools,
    transport::Transport,
};
use pank_gleam::contracts::provider::{
    Build, Event as Input, Interface, Reply, Stream, WindowSlot,
};
use pank_gleam::contracts::tools::Event as Policy;
use serde_json::Value;
use std::{borrow::Cow, collections::BTreeSet};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Invalid action from {0}")]
    Action(&'static str),
    #[error(transparent)]
    Delegation(#[from] delegation::Invalid),
    #[error(transparent)]
    Identifier(#[from] pank_gleam::domain::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),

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
    Refused { message: String },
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
        request: delegation::Action,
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

pub struct Runtime {
    adapter: Adapter,
    agent: tool_policy::Agent,
    delegation: Option<Requests>,
    diagnostics: Vec<String>,
    listeners: std::collections::BTreeMap<String, crate::listeners::registry::Endpoint>,
    strategy: crate::edit::Strategy,
    tools: tools::Registry,
}

pub struct StatusEndpoint {
    pub poll: Option<std::num::NonZeroU32>,
    pub url: String,
}

struct DelegationTool(String);

pub struct Route<'runtime> {
    agent: &'runtime mut tool_policy::Agent,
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
    runtime
        .delegation
        .as_ref()
        .filter(|requests| requests.names.contains("subagents_list"))
        .map(|requests| &requests.sender)
}

fn known(tools: &tools::Registry, name: &str) -> bool {
    tools.actions.contains_key(name)
}

pub async fn phase(
    directory: &std::path::Path,
    number: crate::phase::Phase,
) -> Result<String, Error> {
    let file = directory.join("agent.gleam");
    let source = file.as_path();
    let path = Some(source);
    let label = crate::phase::label(number);
    let event = Policy::Phase(label);
    tool_policy::request(path, event).await.map_err(Error::Io)
}

async fn expand(runtime: &Runtime, names: &BTreeSet<String>) -> Result<BTreeSet<String>, Error> {
    let data = serde_json::to_value(names)?;
    let event = Policy::Roles(data);
    let expanded = tool_policy::invoke(&runtime.agent, event).await?;
    let values: BTreeSet<String> = serde_json::from_value(expanded)?;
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

pub async fn select_tools(
    runtime: &mut Runtime,
    names: Option<&BTreeSet<String>>,
    fresh: bool,
    options: &crate::config::Options,
) -> Result<(), Error> {
    let exact = options.no_tools || !options.tools.is_empty();
    let mut allowed = if exact {
        let requested = options.tools.iter().cloned().collect();
        expand(runtime, &requested).await?
    } else if let Some(selected) = names {
        expand(runtime, selected).await?
    } else {
        let mut available: BTreeSet<String> = runtime.tools.actions.keys().cloned().collect();
        if let Some(requests) = &runtime.delegation {
            let delegation = requests.names.iter().cloned();
            available.extend(delegation);
        }
        available
    };
    if exact && let Some(role) = names {
        let permitted = expand(runtime, role).await?;
        allowed.retain(|name| permitted.contains(name));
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
        let removed = expand(runtime, &excluded).await?;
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

#[must_use]
pub fn listener<'runtime>(
    runtime: &'runtime Runtime,
    name: &str,
) -> Option<&'runtime crate::listeners::registry::Endpoint> {
    if runtime.tools.actions.contains_key(name) {
        runtime.listeners.get(name)
    } else {
        None
    }
}

#[must_use]
pub fn reviews(
    runtime: &Runtime,
) -> std::collections::BTreeMap<&str, &crate::listeners::registry::Endpoint> {
    runtime
        .listeners
        .keys()
        .filter_map(|name| {
            let endpoint = listener(runtime, name)?;
            let key = crate::listeners::registry::review_key(endpoint)?;
            Some((key, endpoint))
        })
        .collect()
}

#[must_use]
pub fn reserved(runtime: &Runtime) -> BTreeSet<String> {
    let mut names: BTreeSet<_> = runtime.tools.actions.keys().cloned().collect();
    if let Some(requests) = &runtime.delegation {
        let delegated = requests.names.iter().cloned();
        names.extend(delegated);
    }
    names
}
pub fn diagnostics(runtime: &mut Runtime) -> Vec<String> {
    std::mem::take(&mut runtime.diagnostics)
}
pub fn extend(runtime: &mut Runtime, offers: Vec<Offer>) -> Result<(), Error> {
    let invalid = Error::Action("tool-registry");
    let mut pending = BTreeSet::new();
    for offer in &offers {
        let name = match offer {
            Offer::Tool { name, .. } | Offer::Listener { name, .. } => name,
        };
        if known(&runtime.tools, name)
            || runtime
                .delegation
                .as_ref()
                .is_some_and(|requests| requests.names.contains(name))
            || !pending.insert(name)
        {
            let message = format!("Tool already registered: {name}");
            let error = std::io::Error::other(message);
            let rejection = Error::Io(error);
            return Err(rejection);
        }
    }
    let registry = &mut runtime.tools;
    let definitions = registry.definitions.as_array_mut().ok_or(invalid)?;
    for offer in offers {
        let (name, definition, action) = match offer {
            Offer::Listener {
                definition,
                name,
                endpoint,
            } => {
                let key = name.clone();
                runtime.listeners.insert(key, endpoint);
                (name, definition, tools::Capability::Listener)
            }
            Offer::Tool {
                definition,
                name,
                registration,
            } => (name, definition, tools::Capability::Extension(registration)),
        };

        definitions.push(definition);
        registry.actions.insert(name, action);
    }
    Ok(())
}

pub async fn delegate(runtime: &mut Runtime, delegation: Delegation) -> Result<(), Error> {
    let data = serde_json::to_value(&delegation.roles)?;
    let event = Policy::Delegation(data);
    let reply = tool_policy::invoke(&runtime.agent, event).await?;
    let schema: DelegationSchema = serde_json::from_value(reply)?;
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
            Capability::Compact | Capability::Codemode | Capability::UiControl => None,
            Capability::Read
            | Capability::Search(_)
            | Capability::Shell
            | Capability::Edit(_)
            | Capability::Write
            | Capability::DebugErrors
            | Capability::DebugUi
            | Capability::Usage
            | Capability::Extension(_)
            | Capability::Listener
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

#[must_use]
pub const fn strategy(runtime: &Runtime) -> crate::edit::Strategy {
    runtime.strategy
}

pub fn initialize(worker: &std::path::Path) {
    let session = crate::gleam_session::shared(worker, crate::shell::launch_gleam);
    drop(session);
}

pub async fn adapter_policy(selected: Option<&Provider>) -> Result<Adapter, Error> {
    providers::adapter(selected).await.map_err(Error::Io)
}

pub async fn runtime(
    provider: &Provider,
    directory: Option<&std::path::Path>,
    strategy: crate::edit::Strategy,
    refresh_min_tokens: u32,
) -> Result<Runtime, Error> {
    let selected = Some(provider);
    let adapter = adapter_policy(selected).await?;
    let path = directory.map(|root| root.join("tools.gleam"));
    let file = path.as_deref();
    let (agent, agent_error) = tool_policy::agent(file).await?;
    let (tools, tool_error) = tools::catalog(file, strategy, refresh_min_tokens).await?;
    let diagnostics = agent_error.into_iter().chain(tool_error).collect();
    Ok(Runtime {
        delegation: None,
        diagnostics,
        listeners: std::collections::BTreeMap::new(),
        adapter,
        agent,
        strategy,
        tools,
    })
}

#[must_use]
pub fn definitions(runtime: &Runtime) -> &Value {
    &runtime.tools.definitions
}

#[must_use]
pub fn policy(runtime: &mut Runtime) -> &mut Adapter {
    &mut runtime.adapter
}

pub async fn request(
    adapter: &mut Adapter,
    provider: &Provider,
    event: Input,
) -> Result<Reply, Error> {
    providers::request(adapter, &provider.name, event)
        .await
        .map_err(Error::Io)
}
pub async fn record(adapter: &mut Adapter, input: Input) -> Result<Value, Error> {
    let Reply::Record(value) = providers::record(adapter, input).await? else {
        let error = Error::Action("session record");
        return Err(error);
    };
    Ok(value)
}
pub async fn invocation(
    runtime: &mut Runtime,
    item: &Value,
) -> Result<Option<(Value, Value)>, Error> {
    let data = item.clone();
    let event = Input::Invocation(data);
    let Reply::Invocation(call) = providers::record(&mut runtime.adapter, event).await? else {
        let error = Error::Action("invocation");
        return Err(error);
    };
    Ok(call)
}
fn interface<'adapter>(
    adapter: &'adapter Adapter,
    provider: &Provider,
) -> Result<&'adapter Interface, Error> {
    let profile = providers::profile(adapter, &provider.name)?;
    Ok(&profile.interface)
}
pub fn is_process(runtime: &mut Runtime, provider: &Provider) -> Result<bool, Error> {
    Ok(matches!(
        interface(&runtime.adapter, provider)?,
        Interface::Process
    ))
}
pub fn is_acp(runtime: &mut Runtime, provider: &Provider) -> Result<bool, Error> {
    Ok(matches!(
        interface(&runtime.adapter, provider)?,
        Interface::Acp
    ))
}
pub async fn acp_config(runtime: &mut Runtime, provider: &Provider) -> Result<acp::Config, Error> {
    let Reply::Configuration(value) =
        request(&mut runtime.adapter, provider, Input::AcpConfig).await?
    else {
        let error = Error::Action("ACP configuration");
        return Err(error);
    };
    serde_json::from_value(value).map_err(Error::Json)
}
pub async fn acp_usage<T>(
    runtime: &mut Runtime,
    provider: &Provider,
    raw: Value,
) -> Result<T, Error>
where
    T: serde::de::DeserializeOwned,
{
    let event = Input::AcpUsage(raw);
    let Reply::Usage(value) = request(&mut runtime.adapter, provider, event).await? else {
        let error = Error::Action("ACP usage");
        return Err(error);
    };
    serde_json::from_value(value).map_err(Error::Json)
}
pub async fn acp_mcp_servers(
    _directory: Option<&std::path::Path>,
) -> Result<Vec<crate::acp_bridge::McpServer>, Error> {
    use pank_gleam::contracts::config::McpConnection;
    let session = crate::gleam_session::current()?;
    let settings = crate::settings_policy::load_config(&session).await?;
    let servers = settings
        .mcp_servers
        .into_iter()
        .map(|server| match server.connection {
            McpConnection::Process { command, .. } => {
                let mut parts = command.into_iter();
                let program = parts.next();
                let remaining: Vec<String> = parts.collect();
                let args = Some(remaining);
                crate::acp_bridge::McpServer {
                    args,
                    command: program,
                    headers: None,
                    name: server.name,
                    url: None,
                }
            }
            McpConnection::Remote { url, headers, .. } => crate::acp_bridge::McpServer {
                args: None,
                command: None,
                headers: (!headers.is_empty()).then_some(headers),
                name: server.name,
                url: Some(url),
            },
        })
        .collect();
    Ok(servers)
}

pub fn label(runtime: &mut Runtime, provider: &Provider) -> Result<String, Error> {
    let profile = providers::profile(&runtime.adapter, &provider.name)?;
    let name = profile.label.clone();
    Ok(name)
}
pub async fn launch(
    runtime: &mut Runtime,
    provider: &Provider,
    instructions: &str,
) -> Result<process::Launch, Error> {
    let event = Input::Launch {
        instructions: instructions.to_owned(),
        tools: runtime.tools.definitions.clone(),
    };
    let Reply::Launched(value, state) = request(&mut runtime.adapter, provider, event).await?
    else {
        let error = Error::Action("launch");
        return Err(error);
    };
    let launch = serde_json::from_value(value)?;
    if providers::state(&runtime.adapter).is_none() {
        providers::advance(&mut runtime.adapter, state);
    }
    Ok(launch)
}
pub async fn activity(
    runtime: &mut Runtime,
    provider: &Provider,
    line: &str,
) -> Result<Activity, Error> {
    let raw = serde_json::from_str(line)?;
    let missing = Error::Action("launch");
    let state = providers::state(&runtime.adapter).ok_or(missing)?;
    let Reply::Activity(data, next) =
        request(&mut runtime.adapter, provider, Input::Line { raw, state }).await?
    else {
        let error = Error::Action("activity");
        return Err(error);
    };
    let activity = serde_json::from_value(data)?;
    providers::advance(&mut runtime.adapter, next);
    Ok(activity)
}
pub async fn process_input(
    runtime: &mut Runtime,
    provider: &Provider,
    restore: bool,
    history: Vec<Value>,
    note: Value,
    completion: Value,
) -> Result<Vec<String>, Error> {
    let missing = Error::Action("launch");
    let state = providers::state(&runtime.adapter).ok_or(missing)?;
    let event = Input::Input {
        restore,
        history,
        note,
        completion,
        state,
    };
    let Reply::Lines(lines, next) = request(&mut runtime.adapter, provider, event).await? else {
        let error = Error::Action("input");
        return Err(error);
    };
    providers::advance(&mut runtime.adapter, next);
    let inputs = lines.iter().map(Value::to_string).collect();
    Ok(inputs)
}
pub async fn replay<'input>(
    runtime: &mut Runtime,
    provider: &Provider,
    items: Vec<&'input Value>,
) -> Result<Vec<Cow<'input, Value>>, Error> {
    let count = items.len();
    let mut replayed = Vec::with_capacity(count);
    for item in items {
        let mut wire = if item.get("type").and_then(Value::as_str) == Some("tool_result") {
            let data = item.clone();
            let event = Input::Replay(data);
            let replay = record(&mut runtime.adapter, event).await?;
            Cow::Owned(replay)
        } else {
            Cow::Borrowed(item)
        };
        if wire.get("inline_context").is_some_and(Value::is_array)
            && let Value::Object(fields) = wire.to_mut()
        {
            fields.remove("inline_context");
            let role = String::from("role");
            let value = String::from("user");
            let user = Value::String(value);
            fields.insert(role, user);
        }
        if wire.get("display_badges").is_some()
            && let Value::Object(fields) = wire.to_mut()
        {
            fields.remove("display_badges");
        }
        if let Some(parts) = wire.get("output").filter(|output| output.is_array()) {
            let Value::Array(values) = parts else {
                let error = Error::Action("tool parts");
                return Err(error);
            };
            let data = values.clone();
            let event = Input::Parts(data);
            let Reply::Content(output) = request(&mut runtime.adapter, provider, event).await?
            else {
                let error = Error::Action("tool parts");
                return Err(error);
            };
            wire.to_mut()["output"] = output;
        }
        replayed.push(wire);
    }
    Ok(replayed)
}

pub fn transport(adapter: &mut Adapter, provider: &Provider) -> Result<Transport, Error> {
    let Interface::Http {
        endpoint,
        auth,
        headers,
        session,
        ..
    } = interface(adapter, provider)?
    else {
        let error = Error::Action("HTTP transport");
        return Err(error);
    };
    Ok(Transport {
        endpoint: endpoint.clone(),
        authentication: providers::authentication(auth),
        headers: headers.clone(),
        session_headers: session.clone(),
    })
}
pub fn status_endpoint(
    adapter: &Adapter,
    provider: &Provider,
) -> Result<Option<StatusEndpoint>, Error> {
    match interface(adapter, provider)? {
        Interface::Http { status, poll, .. } if !status.is_empty() => {
            let endpoint = StatusEndpoint {
                url: status.clone(),
                poll: *poll,
            };
            let result = Some(endpoint);
            Ok(result)
        }
        Interface::Process | Interface::Acp | Interface::Http { .. } => Ok(None),
    }
}
pub fn quota(adapter: &mut Adapter, provider: &Provider) -> Result<Quota, Error> {
    let Interface::Http { windows, .. } = interface(adapter, provider)? else {
        let error = Error::Action("HTTP quota");
        return Err(error);
    };
    Ok(Quota {
        headers: windows.iter().map(|w| w.headers.clone()).collect(),
        paths: windows.iter().map(|w| w.path.clone()).collect(),
    })
}
pub async fn body(
    runtime: &mut Runtime,
    provider: &Provider,
    instructions: &str,
    input: &str,
    key: Option<&str>,
    elapsed: std::time::Duration,
) -> Result<Value, Error> {
    let name = provider.model.clone();
    let seconds = elapsed.as_secs();
    let build = Build {
        elapsed_seconds: i64::try_from(seconds).map_err(std::io::Error::other)?,
        model: pank_gleam::domain::model(name)?,
        effort: provider::thinking_text(&provider.effort).to_owned(),
        instructions: instructions.to_owned(),
        history: serde_json::from_str(input)?,
        tools: runtime.tools.definitions.clone(),
        settings: serde_json::to_value(&provider.settings)?,
        cache: key.map(str::to_owned),
    };
    let payload = Box::new(build);
    let event = Input::Build(payload);
    let Reply::Body(value) = request(&mut runtime.adapter, provider, event).await? else {
        let error = Error::Action("request body");
        return Err(error);
    };
    Ok(value)
}
#[must_use]
pub fn transcript_reader(runtime: &Runtime) -> Option<&str> {
    runtime.tools.actions.iter().find_map(|(name, action)| {
        let name = name.as_str();
        matches!(action, tools::Capability::Sessions(tools::Query::Read)).then_some(name)
    })
}

pub async fn normalize(
    adapter: &mut Adapter,
    provider: &Provider,
    item: &Value,
) -> Result<Value, Error> {
    let data = item.clone();
    let event = Input::Normalize(data);
    let Reply::Item(value) = request(adapter, provider, event).await? else {
        let error = Error::Action("response item");
        return Err(error);
    };
    Ok(value)
}
pub async fn event(adapter: &mut Adapter, provider: &Provider, data: &str) -> Result<Event, Error> {
    let raw = serde_json::from_str(data)?;
    let event = Input::Stream(raw);
    let reply = request(adapter, provider, event).await?;
    if let Reply::Refused { message } = reply {
        return Ok(Event::Refused { message });
    }
    let Reply::Stream(stream) = reply else {
        let error = Error::Action("response event");
        return Err(error);
    };
    match stream {
        Stream::Text(delta) => Ok(Event::Delta { delta }),
        Stream::Failure(message) => Ok(Event::Failure { message }),
        Stream::Completed { output, usage } => Ok(Event::Completed {
            response: Response { output, usage },
        }),
        Stream::Failed(response) => Ok(Event::Failed { response }),
        Stream::Limits(rate_limits) => Ok(Event::Limits { rate_limits }),
        Stream::Reasoning(active) => {
            let reasoning = Event::Reasoning(active);
            Ok(reasoning)
        }
        Stream::Message => Ok(Event::Message),
        Stream::Ignore => Ok(Event::Metadata),
    }
}
pub async fn slot(adapter: &mut Adapter, provider: &Provider, minutes: u32) -> Result<Slot, Error> {
    let event = Input::QuotaSlot(minutes);
    let Reply::Slot(slot) = request(adapter, provider, event).await? else {
        let error = Error::Action("quota slot");
        return Err(error);
    };
    match slot {
        WindowSlot::Short => Ok(Slot::Short),
        WindowSlot::Long => Ok(Slot::Long),
        WindowSlot::Untracked => Ok(Slot::Ignore),
    }
}
pub async fn instructions(
    runtime: &mut Runtime,
    omitted: String,
    prompt: &str,
) -> Result<String, Error> {
    let event = Policy::Instructions {
        omitted,
        prompt: prompt.to_owned(),
    };
    agent_text(&runtime.agent, event).await
}
async fn agent_text(policy: &tool_policy::Agent, event: Policy) -> Result<String, Error> {
    let value = tool_policy::invoke(policy, event).await?;
    serde_json::from_value(value).map_err(Error::Json)
}

async fn assignment(request: &mut Value) -> Result<Policy, Error> {
    let invalid = Error::Action("delegation-request");
    let fields = request.as_object_mut().ok_or(invalid)?;
    let cwd = fields
        .get("cwd")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .ok_or(delegation::Invalid::Spawn)?;
    let directory = tokio::fs::canonicalize(cwd).await?;
    let workspace = serde_json::to_value(&directory)?;
    let key = String::from("cwd");
    fields.insert(key, workspace);
    let label = match fields.remove("phase") {
        Some(Value::String(text)) => text,
        Some(Value::Number(number)) if number.is_u64() => number.to_string(),
        _ => {
            let error = Error::Action("PLAN.md phase");
            return Err(error);
        }
    };
    let phase = crate::phase::parse(&label).map_err(std::io::Error::other)?;
    let path = directory.join("PLAN.md");
    let plan = crate::local_text::read(&path).await.map_err(|error| {
        let kind = error.kind();
        let message = format!("PLAN.md: {error}");
        std::io::Error::new(kind, message)
    })?;
    let scope = crate::phase::section(&plan, phase).map_err(std::io::Error::other)?;
    let commands: Vec<String> = if let Some(value) = fields.remove("verification") {
        serde_json::from_value(value)?
    } else {
        let file = directory.join(".pank/verification.json");
        match crate::config::optional(&file).await? {
            Some(text) => serde_json::from_str(&text)?,
            None => Vec::new(),
        }
    };
    if commands.iter().any(|command| command.trim().is_empty()) {
        let error = Error::Action("verification commands");
        return Err(error);
    }
    let verification = commands.join("\n");
    let policy = Policy::Assignment {
        scope,
        verification,
    };
    Ok(policy)
}

pub async fn delegation_request(route: &mut Route<'_>) -> Result<delegation::Action, Error> {
    let arguments = serde_json::from_str(route.arguments)?;
    let event = Policy::Delegate {
        name: route.name.0.clone(),
        arguments,
    };
    let mut request = tool_policy::invoke(route.agent, event).await?;
    if request.is_null() {
        let invalid = Error::Action("delegation-request");
        return Err(invalid);
    }
    let action = request.get("action").and_then(Value::as_str);
    if action == Some("spawn") {
        let phase_event = assignment(&mut request).await?;
        let message = agent_text(route.agent, phase_event).await?;
        let invalid = Error::Action("delegation-request");
        let fields = request.as_object_mut().ok_or(invalid)?;
        let key = String::from("message");
        let value = Value::String(message);
        fields.insert(key, value);
    }
    let raw = serde_json::to_string(&request)?;
    delegation::request(&raw, route.requests.limit)
        .await
        .map_err(Error::Delegation)
}

pub async fn send(
    route: &mut Route<'_>,
    action: Action,
) -> Result<(), tokio::sync::mpsc::error::SendError<Action>> {
    route.requests.sender.send(action).await
}

pub async fn delegation_result(route: Route<'_>, response: String) -> Result<String, Error> {
    let response = if response.starts_with('[') {
        let mut rows: Vec<Value> = serde_json::from_str(&response)?;
        crate::review::refresh_all(&mut rows).await;
        Value::Array(rows)
    } else {
        Value::String(response)
    };
    let event = Policy::ResultOf {
        name: route.name.0,
        arguments: serde_json::from_str(route.arguments)?,
        response,
    };
    agent_text(route.agent, event).await
}

pub async fn job_request(
    runtime: &mut Runtime,
    arguments: &str,
    running: usize,
) -> Result<String, Error> {
    let event = Policy::JobRequest {
        arguments: serde_json::from_str(arguments)?,
        running: u32::try_from(running).map_err(std::io::Error::other)?,
    };
    let result = tool_policy::invoke(&runtime.agent, event).await?;
    serde_json::to_string(&result).map_err(Error::Json)
}

pub async fn job_notice(runtime: &mut Runtime, report: &str) -> Result<String, Error> {
    let text = report.to_owned();
    let event = Policy::JobNotice(text);
    agent_text(&runtime.agent, event).await
}

pub async fn schedule(
    runtime: &mut Runtime,
    calls: usize,
    messages: usize,
) -> Result<Schedule, Error> {
    let event = Policy::Schedule {
        calls: u32::try_from(calls).map_err(std::io::Error::other)?,
        messages: u32::try_from(messages).map_err(std::io::Error::other)?,
    };
    let action = agent_text(&runtime.agent, event).await?;
    clap::ValueEnum::from_str(&action, false).map_err(|reason| {
        tracing::error!(%reason);
        Error::Action("schedule")
    })
}

pub async fn round_action(
    runtime: &mut Runtime,
    calls: usize,
    messages: usize,
) -> Result<Round, Error> {
    let event = Policy::Round {
        calls: u32::try_from(calls).map_err(std::io::Error::other)?,
        messages: u32::try_from(messages).map_err(std::io::Error::other)?,
    };
    let action = agent_text(&runtime.agent, event).await?;
    clap::ValueEnum::from_str(&action, false).map_err(|reason| {
        tracing::error!(%reason);
        Error::Action("after-round")
    })
}
