use crate::{
    acp_bridge::{self as bridge, McpServer},
    process, provider,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const PROTOCOL_VERSION: u64 = 1;
const AUTH_ERROR_CODE: i64 = -32000;
const METHOD_NOT_FOUND: i64 = -32601;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Auth(String),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Process(#[from] process::Error),
    #[error("{0}")]
    Protocol(String),
    #[error("{0}")]
    Rejected(String),
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize)]
pub struct Config {
    pub arguments: Vec<String>,
    pub auth_method: Option<String>,
    pub command: String,
    pub eager_since: Option<String>,
    pub effort_option: Option<String>,
    pub environment: Vec<(String, String)>,
    pub hidden: Vec<String>,
    pub http_mcp: Option<bool>,
    pub missing: String,
    pub model_option: Option<String>,
    pub session_extension: Option<String>,
    pub signed_out: String,
    pub tool_instructions: Option<String>,
    pub tool_title: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Selection {
    effort: String,
    model: String,
}

#[derive(Debug)]
struct Selector {
    current: String,
    id: String,
}

#[derive(Debug)]
struct Prompt {
    accumulated: String,
    context: Option<crate::requests::Occupancy>,
    id: u64,
    metadata: Option<Value>,
}

#[derive(Debug)]
pub struct State {
    active_prompt: Option<Prompt>,
    appended: bool,
    bridge: Option<bridge::Bridge>,
    config: Config,
    effort: Option<Selector>,
    http_mcp: bool,
    instructions: String,
    load_session: bool,
    model: Option<Selector>,
    next_id: u64,
    open_tools: BTreeSet<String>,
    session_id: String,
}

#[derive(Debug)]
pub enum Event {
    Calls(Vec<Value>),
    Failed {
        message: String,
        settled: bool,
    },
    Finished {
        items: Vec<Value>,
        session: Value,
        context: Option<crate::requests::Occupancy>,
        metadata: Option<Value>,
    },
    Ignore,
    Reasoning(bool),
    Started,
    Text(String),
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

#[must_use]
pub fn compatible(state: &State, config: &Config, definitions: &Value, instructions: &str) -> bool {
    &state.config == config
        && state.instructions == instructions
        && match &state.bridge {
            Some(active) => bridge::matches(active, definitions),
            None => !state.http_mcp || definitions.as_array().is_some_and(Vec::is_empty),
        }
}

fn version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.trim_start_matches('v').split('.');
    let (Ok(major), Ok(minor), Ok(patch)) = (
        parts.next()?.parse(),
        parts.next()?.parse(),
        parts.next()?.parse(),
    ) else {
        return None;
    };
    Some([major, minor, patch])
}

fn guidance(state: &State) -> String {
    if state.bridge.is_some()
        && let Some(hint) = &state.config.tool_instructions
    {
        return format!("{hint}\n{}", state.instructions);
    }
    state.instructions.clone()
}

fn field(fields: &mut serde_json::Map<String, Value>, name: &str, value: Value) {
    let key = name.to_owned();
    fields.insert(key, value);
}

fn session_params(
    state: &mut State,
    init: &Value,
    cwd: &str,
    servers: Vec<Value>,
) -> serde_json::Map<String, Value> {
    let mut params = serde_json::Map::new();
    let directory = Value::from(cwd);
    let list = Value::Array(servers);
    field(&mut params, "cwd", directory);
    field(&mut params, "mcpServers", list);
    let Some(key) = &state.config.session_extension else {
        return params;
    };
    let mut meta = serde_json::Map::new();
    if init
        .pointer("/agentCapabilities/_meta")
        .and_then(|fields| fields.get(key))
        .and_then(|extension| extension.pointer("/systemPrompt/append"))
        .and_then(Value::as_bool)
        == Some(true)
    {
        let prompt = json!({"append": guidance(state)});
        field(&mut meta, "systemPrompt", prompt);
        state.appended = true;
    }
    if state.bridge.is_some()
        && let Some(minimum) = state.config.eager_since.as_deref().and_then(version)
        && init
            .pointer("/agentInfo/version")
            .and_then(Value::as_str)
            .and_then(version)
            .is_some_and(|current| current >= minimum)
    {
        let eager = json!(["pank"]);
        field(&mut meta, "eagerMcpServers", eager);
    }
    if !meta.is_empty() {
        let fields = json!({(key): meta});
        field(&mut params, "_meta", fields);
    }
    params
}

fn next_id(state: &mut State) -> u64 {
    let id = state.next_id;
    state.next_id += 1;
    id
}

fn send_request(
    process: &process::Process,
    id: u64,
    method: &str,
    params: &Value,
) -> Result<(), Error> {
    let payload = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    let line = serde_json::to_string(&payload)?;
    let lines = [line];
    process::write(process, &lines);
    Ok(())
}

fn send_reply(process: &process::Process, id: &Value, result: &Value) -> Result<(), Error> {
    let payload = json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    });
    let line = serde_json::to_string(&payload)?;
    let lines = [line];
    process::write(process, &lines);
    Ok(())
}

fn send_error_reply(
    process: &process::Process,
    id: &Value,
    code: i64,
    message: &str,
) -> Result<(), Error> {
    let payload = json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        },
    });
    let line = serde_json::to_string(&payload)?;
    let lines = [line];
    process::write(process, &lines);
    Ok(())
}

fn cancel_notification(session_id: &str) -> Result<String, Error> {
    let payload = json!({
        "jsonrpc": "2.0",
        "method": "session/cancel",
        "params": {
            "sessionId": session_id,
        },
    });
    let line = serde_json::to_string(&payload)?;
    Ok(line)
}

fn format_mcp(servers: &[McpServer], http_mcp: bool) -> Vec<Value> {
    let mut formatted = Vec::new();
    for server in servers {
        if let Some(command) = &server.command {
            let args = match &server.args {
                Some(items) => items.clone(),
                None => Vec::new(),
            };
            let entry = json!({
                "name": server.name,
                "command": command,
                "args": args,
                "env": [],
            });
            formatted.push(entry);
            continue;
        }
        if http_mcp && let Some(url) = &server.url {
            let headers = match &server.headers {
                Some(pairs) => pairs
                    .iter()
                    .map(|(name, value)| json!({"name": name, "value": value}))
                    .collect::<Vec<_>>(),
                None => Vec::new(),
            };
            let entry = json!({
                "type": "http",
                "name": server.name,
                "url": url,
                "headers": headers,
            });
            formatted.push(entry);
        }
    }
    formatted
}

fn select_permission_option(options: &[Value]) -> Option<&str> {
    let preferred = ["allow_always", "allow_once"];
    for kind in preferred {
        for option in options {
            if option.get("kind").and_then(Value::as_str) == Some(kind)
                && let Some(id) = option.get("optionId").and_then(Value::as_str)
            {
                return Some(id);
            }
        }
    }
    for option in options {
        if let Some(id) = option.get("optionId").and_then(Value::as_str) {
            return Some(id);
        }
    }
    None
}

fn handle_agent_request(
    process: &process::Process,
    message: &Value,
    cancelling: bool,
) -> Result<(), Error> {
    let method = message.get("method").and_then(Value::as_str);
    match (message.get("id"), method) {
        (Some(id), Some("session/request_permission")) => {
            reply_permission(process, id, message, cancelling)
        }
        (Some(id), Some(_)) => {
            send_error_reply(process, id, METHOD_NOT_FOUND, "Method not supported")
        }
        _ => Ok(()),
    }
}

fn reply_permission(
    process: &process::Process,
    id: &Value,
    message: &Value,
    cancelling: bool,
) -> Result<(), Error> {
    if cancelling {
        let outcome = json!({"outcome": {"outcome": "cancelled"}});
        return send_reply(process, id, &outcome);
    }
    let options = message
        .pointer("/params/options")
        .and_then(Value::as_array)
        .map(Vec::as_slice);
    let chosen = options.and_then(select_permission_option);
    let outcome = match chosen {
        Some(option_id) => json!({
            "outcome": {
                "outcome": "selected",
                "optionId": option_id,
            }
        }),
        None => json!({"outcome": {"outcome": "cancelled"}}),
    };
    send_reply(process, id, &outcome)
}

fn parse_error(config: &Config, error: &Value) -> Error {
    let code = error.get("code").and_then(Value::as_i64);
    if code == Some(AUTH_ERROR_CODE) {
        let message = config.signed_out.clone();
        return Error::Auth(message);
    }
    let message = match error.get("message").and_then(Value::as_str) {
        Some(text) if !text.is_empty() => text.to_owned(),
        _ => error.to_string(),
    };
    Error::Rejected(message)
}

async fn await_response(
    process: &mut process::Process,
    config: &Config,
    expected_id: u64,
) -> Result<Value, Error> {
    loop {
        let line = process::read(process).await?;
        let message: Value = match serde_json::from_str(&line) {
            Ok(parsed) => parsed,
            Err(error) => {
                tracing::debug!(%error, "ignoring non-json ACP line");
                continue;
            }
        };
        if message.get("method").is_some() && message.get("id").is_some() {
            handle_agent_request(process, &message, false)?;
            continue;
        }
        if message.get("id").and_then(Value::as_u64) != Some(expected_id) {
            continue;
        }
        if let Some(error) = message.get("error") {
            let failure = parse_error(config, error);
            return Err(failure);
        }
        let result = match message.get("result") {
            Some(value) => value.clone(),
            None => Value::Null,
        };
        return Ok(result);
    }
}

fn pick_auth_method(config: &Config, methods: &[Value]) -> Option<String> {
    if let Some(id) = config.auth_method.as_deref() {
        for method in methods {
            if method.get("id").and_then(Value::as_str) == Some(id) {
                return config.auth_method.clone();
            }
        }
    }
    methods
        .first()
        .and_then(|method| method.get("id"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn selector(options: &[Value], configured: Option<&str>, category: &str) -> Option<Selector> {
    let option = options.iter().find(|option| {
        option.get("type").and_then(Value::as_str) == Some("select")
            && match configured {
                Some(id) => option.get("id").and_then(Value::as_str) == Some(id),
                None => option.get("category").and_then(Value::as_str) == Some(category),
            }
    })?;
    Some(Selector {
        id: option.get("id")?.as_str()?.to_owned(),
        current: option.get("currentValue")?.as_str()?.to_owned(),
    })
}

fn apply_config_options(state: &mut State, options: &[Value]) {
    let model = state.config.model_option.as_deref();
    let effort = state.config.effort_option.as_deref();
    state.model = selector(options, model, "model");
    state.effort = selector(options, effort, "thought_level");
}

fn spawn_process(config: &Config) -> Result<process::Process, Error> {
    let launch = process::Launch {
        arguments: config.arguments.clone(),
        command: config.command.clone(),
        environment: config.environment.clone(),
        hidden: config.hidden.clone(),
        identity: String::new(),
        input: Vec::new(),
        interrupt: String::new(),
        missing: config.missing.clone(),
    };
    let started = process::start(&launch, &[])?;
    Ok(started)
}

async fn open_session(
    process: &mut process::Process,
    state: &mut State,
    cwd: &str,
    mcp_servers: &[McpServer],
    resume_session: Option<&str>,
    init: &Value,
) -> Result<bool, Error> {
    let servers = format_mcp(mcp_servers, state.http_mcp);
    let params = session_params(state, init, cwd, servers);
    if state.load_session
        && let Some(saved_id) = resume_session
    {
        let load_id = next_id(state);
        let mut load = params.clone();
        let id = Value::from(saved_id);
        field(&mut load, "sessionId", id);
        let load = Value::Object(load);
        send_request(process, load_id, "session/load", &load)?;
        match await_response(process, &state.config, load_id).await {
            Ok(result) => {
                saved_id.clone_into(&mut state.session_id);
                if let Some(options) = result.get("configOptions").and_then(Value::as_array) {
                    apply_config_options(state, options);
                }
                return Ok(true);
            }
            Err(error) if matches!(error, Error::Auth(_)) => return Err(error),
            Err(error) => {
                tracing::warn!(event = "acp_session_load_failed", %error);
            }
        }
    }
    let new_id = next_id(state);
    let params = Value::Object(params);
    send_request(process, new_id, "session/new", &params)?;
    let result = await_response(process, &state.config, new_id).await?;
    let session_id = result
        .get("sessionId")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            let message = "ACP session/new returned no sessionId".to_owned();
            Error::Protocol(message)
        })?;
    session_id.clone_into(&mut state.session_id);
    if let Some(options) = result.get("configOptions").and_then(Value::as_array) {
        apply_config_options(state, options);
    }
    Ok(false)
}

pub async fn start(
    config: Config,
    cwd: &str,
    mcp_servers: &[McpServer],
    selection: &Selection,
    resume_session: Option<&str>,
    definitions: &Value,
    instructions: &str,
) -> Result<(process::Process, State, bool), Error> {
    let mut process = spawn_process(&config)?;
    let mut state = State {
        active_prompt: None,
        instructions: instructions.to_owned(),
        appended: false,
        bridge: None,
        config,
        effort: None,
        http_mcp: false,
        load_session: false,
        model: None,
        next_id: 1,
        open_tools: BTreeSet::new(),
        session_id: String::new(),
    };
    let init_id = next_id(&mut state);
    let init_params = json!({
        "protocolVersion": PROTOCOL_VERSION,
        "clientCapabilities": {},
    });
    send_request(&process, init_id, "initialize", &init_params)?;
    let init = await_response(&mut process, &state.config, init_id).await?;
    if init.get("protocolVersion").and_then(Value::as_u64) != Some(PROTOCOL_VERSION) {
        let message = "ACP initialize requires protocolVersion 1".to_owned();
        let error = Error::Protocol(message);
        return Err(error);
    }
    state.load_session = init
        .pointer("/agentCapabilities/loadSession")
        .and_then(Value::as_bool)
        == Some(true);
    state.http_mcp = state.config.http_mcp == Some(true)
        || init
            .pointer("/agentCapabilities/mcpCapabilities/http")
            .and_then(Value::as_bool)
            == Some(true);
    if let Some(methods) = init.get("authMethods").and_then(Value::as_array)
        && let Some(method_id) = pick_auth_method(&state.config, methods)
    {
        let auth_id = next_id(&mut state);
        let auth_params = json!({"methodId": method_id});
        send_request(&process, auth_id, "authenticate", &auth_params)?;
        if let Err(error) = await_response(&mut process, &state.config, auth_id).await {
            return Err(match error {
                Error::Auth(message) => Error::Auth(message),
                Error::Rejected(_) => {
                    let message = state.config.signed_out.clone();
                    Error::Auth(message)
                }
                other @ (Error::Json(_) | Error::Process(_) | Error::Protocol(_)) => other,
            });
        }
    }
    let mut servers = mcp_servers.to_vec();
    if state.http_mcp
        && definitions
            .as_array()
            .is_some_and(|tools| !tools.is_empty())
    {
        if servers.iter().any(|server| server.name == "pank") {
            let message = "MCP name pank is reserved for session tools".to_owned();
            let error = Error::Protocol(message);
            return Err(error);
        }
        let (active, server) = bridge::start(definitions)
            .await
            .map_err(|error| Error::Protocol(format!("ACP tools: {error}")))?;
        state.bridge = Some(active);
        servers.push(server);
    }
    let resumed = open_session(
        &mut process,
        &mut state,
        cwd,
        &servers,
        resume_session,
        &init,
    )
    .await?;
    let cancel = cancel_notification(&state.session_id)?;
    process::set_interrupt(&process, cancel);
    apply_selection(&mut process, &mut state, selection).await?;
    Ok((process, state, resumed))
}

async fn set_option(
    process: &mut process::Process,
    state: &mut State,
    option_id: &str,
    value: &str,
) -> Result<(), Error> {
    let id = next_id(state);
    let params = json!({
        "sessionId": state.session_id,
        "configId": option_id,
        "value": value,
    });
    send_request(process, id, "session/set_config_option", &params)?;
    let result = await_response(process, &state.config, id).await?;
    let options = result
        .get("configOptions")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            let message = "ACP session/set_config_option returned no configOptions".to_owned();
            Error::Protocol(message)
        })?;
    apply_config_options(state, options);
    Ok(())
}

pub async fn apply_selection(
    process: &mut process::Process,
    state: &mut State,
    selection: &Selection,
) -> Result<(), Error> {
    if let Some(model) = &state.model
        && model.current != selection.model
    {
        let id = model.id.clone();
        set_option(process, state, &id, &selection.model).await?;
    }
    if let Some(effort) = &state.effort
        && effort.current != selection.effort
    {
        let id = effort.id.clone();
        set_option(process, state, &id, &selection.effort).await?;
    }
    Ok(())
}

#[must_use]
pub fn selection(active: &provider::Provider) -> Selection {
    let effort = provider::thinking_text(&active.effort).to_owned();
    let model = active.model.clone();
    Selection { effort, model }
}

fn item_text(item: &Value) -> String {
    let Some(value) = item.get("content") else {
        return String::new();
    };
    if let Some(text) = value.as_str() {
        return text.to_owned();
    }
    let Some(parts) = value.as_array() else {
        return String::new();
    };
    let mut joined = String::new();
    for part in parts {
        if let Some(text) = part.get("text").and_then(Value::as_str) {
            joined.push_str(text);
        }
    }
    joined
}

fn transcribe(item: &Value) -> Option<String> {
    let role = item.get("role").and_then(Value::as_str);
    if role.is_none() {
        if let Some(name) = item.get("name").and_then(Value::as_str) {
            let mut line = format!("Tool call {name}: ");
            if let Some(args) = item.get("arguments").and_then(Value::as_str) {
                line.push_str(args);
            }
            return Some(line);
        }
        if let Some(output) = item.get("output").and_then(Value::as_str) {
            return Some(format!("Tool result: {output}"));
        }
        return None;
    }
    let text = item_text(item);
    if text.is_empty() {
        return None;
    }
    match role {
        Some("assistant") => Some(format!("Assistant: {text}")),
        Some("developer") => Some(format!("<developer-message>\n{text}\n</developer-message>")),
        Some(_) => Some(format!("User: {text}")),
        None => None,
    }
}

fn spoken_prompts(items: &[Value], restore: bool) -> Vec<String> {
    if !restore {
        let mut prompts = Vec::new();
        for item in items {
            let role = item.get("role").and_then(Value::as_str);
            if matches!(role, Some("user" | "developer")) {
                let text = item_text(item);
                if text.is_empty() {
                    continue;
                }
                if role == Some("developer") {
                    prompts.push(format!("<developer-message>\n{text}\n</developer-message>"));
                } else {
                    prompts.push(text);
                }
            }
        }
        return prompts;
    }
    let trailing = items
        .iter()
        .rev()
        .take_while(|item| {
            let role = item.get("role").and_then(Value::as_str);
            matches!(role, Some("user" | "developer"))
        })
        .count();
    let split = items.len().saturating_sub(trailing);
    let (older, latest) = items.split_at(split);
    let mut parts = Vec::new();
    let history = older.iter().filter_map(transcribe).collect::<Vec<_>>();
    if !history.is_empty() {
        let joined = history.join("\n\n");
        parts.push(format!(
            "<conversation-history>\n{joined}\n</conversation-history>"
        ));
    }
    for item in latest {
        let text = item_text(item);
        if text.is_empty() {
            continue;
        }
        if item.get("role").and_then(Value::as_str) == Some("developer") {
            parts.push(format!("<developer-message>\n{text}\n</developer-message>"));
        } else {
            parts.push(text);
        }
    }
    parts
}

pub fn submit(
    process: &process::Process,
    state: &mut State,
    mode: &str,
    items: &[Value],
    note: Option<&Value>,
    completion: Option<&Value>,
) -> Result<(), Error> {
    if let Some(active) = &mut state.bridge
        && bridge::respond(active, items)
    {
        Ok(())
    } else {
        send_prompt(process, state, mode, items, note, completion)
    }
}

fn send_prompt(
    process: &process::Process,
    state: &mut State,
    mode: &str,
    items: &[Value],
    note: Option<&Value>,
    completion: Option<&Value>,
) -> Result<(), Error> {
    let restore = mode == "restore";
    let instructions = guidance(state);
    let mut blocks = Vec::new();
    if restore && !state.appended && !instructions.is_empty() {
        blocks.push(format!(
            "<project-instructions>\n{instructions}\n</project-instructions>"
        ));
    }
    if let Some(item) = note {
        let text = item_text(item);
        if !text.is_empty() {
            blocks.push(format!("<developer-message>\n{text}\n</developer-message>"));
        }
    }
    let spoken = spoken_prompts(items, restore);
    blocks.extend(spoken);
    if let Some(item) = completion {
        let text = item_text(item);
        if !text.is_empty() {
            blocks.push(format!("<developer-message>\n{text}\n</developer-message>"));
        }
    }
    if blocks.is_empty() {
        let continuation = "Continue.".to_owned();
        blocks.push(continuation);
    }
    let prompt = blocks
        .into_iter()
        .map(|text| json!({"type": "text", "text": text}))
        .collect::<Vec<_>>();
    let id = next_id(state);
    let params = json!({
        "sessionId": state.session_id,
        "prompt": prompt,
    });
    send_request(process, id, "session/prompt", &params)?;
    if let Some(active) = &mut state.bridge {
        bridge::begin(active);
    }
    state.active_prompt = Some(Prompt {
        id,
        accumulated: String::new(),
        context: None,
        metadata: None,
    });
    state.open_tools.clear();
    Ok(())
}

fn tool_output_text(update: &Value) -> String {
    if let Some(raw) = update.get("rawOutput") {
        if let Some(text) = raw.as_str() {
            return text.to_owned();
        }
        return raw.to_string();
    }
    let Some(content) = update.get("content").and_then(Value::as_array) else {
        return String::new();
    };
    let mut lines = Vec::new();
    for entry in content {
        let text = entry.pointer("/content/text").and_then(Value::as_str);
        if let Some(value) = text {
            let line = value.to_owned();
            lines.push(line);
        }
    }
    lines.join("\n")
}

fn bridged(state: &State, update: &Value, title: Option<&str>) -> bool {
    state.bridge.is_some()
        && (update
            .pointer("/rawInput/ServerName")
            .and_then(Value::as_str)
            == Some("pank")
            || state
                .config
                .tool_title
                .as_ref()
                .is_some_and(|prefix| title.is_some_and(|text| text.starts_with(prefix))))
}

fn handle_update(state: &mut State, update: &Value) -> Event {
    let Some(kind) = update.get("sessionUpdate").and_then(Value::as_str) else {
        return Event::Ignore;
    };
    match kind {
        "agent_thought_chunk" => Event::Reasoning(true),
        "agent_message_chunk" => {
            let text = update
                .pointer("/content/text")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let Some(delta) = text else {
                return Event::Ignore;
            };
            if let Some(prompt) = &mut state.active_prompt {
                prompt.accumulated.push_str(&delta);
            }
            Event::Text(delta)
        }
        "tool_call" => {
            let Some(call) = update.get("toolCallId").and_then(Value::as_str) else {
                return Event::Ignore;
            };
            let title = update.get("title").and_then(Value::as_str);
            if bridged(state, update, title) {
                return Event::Ignore;
            }
            let name = match title {
                Some(text) if !text.is_empty() => text.to_owned(),
                _ => "tool".to_owned(),
            };
            let arguments = match update.get("rawInput") {
                Some(Value::String(text)) => text.clone(),
                Some(other) if !other.is_null() => other.to_string(),
                _ => "{}".to_owned(),
            };
            let id = call.to_owned();
            state.open_tools.insert(id);
            Event::ToolStarted {
                arguments,
                call: call.to_owned(),
                name,
            }
        }
        "tool_call_update" => {
            let Some(call) = update.get("toolCallId").and_then(Value::as_str) else {
                return Event::Ignore;
            };
            if !state.open_tools.contains(call) {
                return Event::Ignore;
            }
            let status = update.get("status").and_then(Value::as_str);
            if status == Some("completed") {
                state.open_tools.remove(call);
                let output = tool_output_text(update);
                return Event::ToolFinished {
                    call: call.to_owned(),
                    output,
                };
            }
            if status == Some("failed") {
                state.open_tools.remove(call);
                let output = tool_output_text(update);
                return Event::ToolFailed {
                    call: call.to_owned(),
                    output,
                };
            }
            if let Some(title) = update.get("title").and_then(Value::as_str)
                && !title.is_empty()
            {
                return Event::ToolLabel {
                    call: call.to_owned(),
                    label: title.to_owned(),
                };
            }
            Event::Ignore
        }
        "usage_update" => {
            if let Some(prompt) = &mut state.active_prompt
                && let Ok(context) = serde::Deserialize::deserialize(update)
            {
                prompt.context = Some(context);
                if let Some(metadata @ Value::Object(_)) = update.get("_meta") {
                    let opaque = metadata.clone();
                    prompt.metadata = Some(opaque);
                }
            }
            Event::Ignore
        }
        "config_option_update" => {
            if let Some(options) = update.get("configOptions").and_then(Value::as_array) {
                apply_config_options(state, options);
            }
            Event::Ignore
        }
        _ => Event::Ignore,
    }
}

pub fn drain_open_tool(state: &mut State) -> Option<String> {
    state.open_tools.pop_first()
}

pub async fn advance(
    process: &mut process::Process,
    state: &mut State,
    cancelling: bool,
) -> Result<Event, Error> {
    let line = if let (Some(active), Some(prompt)) = (&mut state.bridge, &mut state.active_prompt) {
        if cancelling {
            bridge::end(active);
            process::read(process).await?
        } else {
            tokio::select! {
                result = process::read(process) => result?,
                request = bridge::receive(active) => {
                    let item = request.map_err(|error|Error::Protocol(error.to_string()))?;
                    let mut items = Vec::new();
                    let text = std::mem::take(&mut prompt.accumulated);
                    if !text.is_empty() {items.push(json!({"role":"assistant","content":text}));}
                    items.push(item);
                    return Ok(Event::Calls(items));
                }
            }
        }
    } else {
        process::read(process).await?
    };
    let message: Value = match serde_json::from_str(&line) {
        Ok(parsed) => parsed,
        Err(error) => {
            tracing::debug!(%error, "ignoring non-json ACP line");
            return Ok(Event::Ignore);
        }
    };
    if message.get("method").is_some() && message.get("id").is_some() {
        handle_agent_request(process, &message, cancelling)?;
        return Ok(Event::Ignore);
    }
    if message.get("method").and_then(Value::as_str) == Some("session/update") {
        let session = state.session_id.as_str();
        if message.pointer("/params/sessionId").and_then(Value::as_str) != Some(session) {
            return Ok(Event::Ignore);
        }
        let Some(update) = message.pointer("/params/update") else {
            return Ok(Event::Ignore);
        };
        let event = handle_update(state, update);
        return Ok(event);
    }
    let response_id = message.get("id").and_then(Value::as_u64);
    if let Some(prompt) = state
        .active_prompt
        .take_if(|prompt| Some(prompt.id) == response_id)
    {
        if let Some(active) = &mut state.bridge {
            bridge::end(active);
        }
        if let Some(error) = message.get("error") {
            let parsed = parse_error(&state.config, error);
            return Ok(Event::Failed {
                message: parsed.to_string(),
                settled: true,
            });
        }
        if !matches!(
            message
                .pointer("/result/stopReason")
                .and_then(Value::as_str),
            Some("end_turn" | "max_tokens" | "max_turn_requests" | "refusal" | "cancelled")
        ) {
            let reason = "Invalid ACP session/prompt stopReason".to_owned();
            let error = Error::Protocol(reason);
            return Err(error);
        }
        let text = prompt.accumulated;
        let items = if text.is_empty() {
            Vec::new()
        } else {
            vec![json!({"role": "assistant", "content": text})]
        };
        let session = json!({"id": state.session_id});
        return Ok(Event::Finished {
            items,
            session,
            context: prompt.context,
            metadata: prompt.metadata,
        });
    }
    Ok(Event::Ignore)
}
