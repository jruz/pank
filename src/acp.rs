use crate::{process, provider};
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
    pub effort_option: Option<String>,
    pub environment: Vec<(String, String)>,
    pub hidden: Vec<String>,
    pub missing: String,
    pub model_option: Option<String>,
    pub signed_out: String,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize)]
pub struct McpServer {
    pub args: Option<Vec<String>>,
    pub command: Option<String>,
    pub headers: Option<Vec<(String, String)>>,
    pub name: String,
    pub url: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Selection {
    pub effort: String,
    pub model: String,
}

#[derive(Debug)]
pub struct State {
    accumulated: String,
    active_prompt: Option<u64>,
    config: Config,
    current_effort: Option<String>,
    current_model: Option<String>,
    effort_option: Option<String>,
    http_mcp: bool,
    last_usage: Option<Value>,
    load_session: bool,
    model_option: Option<String>,
    next_id: u64,
    open_tools: BTreeSet<String>,
    session_id: String,
}

#[derive(Debug)]
pub enum Event {
    Failed {
        message: String,
        settled: bool,
    },
    Finished {
        items: Vec<Value>,
        session: Value,
        usage: Option<Value>,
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
pub const fn config(state: &State) -> &Config {
    &state.config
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

fn capability_bool(capabilities: &Value, camel: &str, snake: &str) -> bool {
    let first = capabilities.get(camel).and_then(Value::as_bool);
    let second = capabilities.get(snake).and_then(Value::as_bool);
    matches!(first, Some(true)) || matches!(second, Some(true))
}

fn nested_capability_bool(
    capabilities: &Value,
    camel_parent: &str,
    snake_parent: &str,
    field: &str,
) -> bool {
    let first = capabilities
        .get(camel_parent)
        .and_then(|parent| parent.get(field))
        .and_then(Value::as_bool);
    let second = capabilities
        .get(snake_parent)
        .and_then(|parent| parent.get(field))
        .and_then(Value::as_bool);
    matches!(first, Some(true)) || matches!(second, Some(true))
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

fn find_option(
    options: &[Value],
    configured: Option<&str>,
    category: &str,
    fallback_id: &str,
) -> Option<(String, Option<String>)> {
    if let Some(target) = configured {
        for option in options {
            if option.get("id").and_then(Value::as_str) == Some(target) {
                let current = option
                    .get("currentValue")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                return Some((target.to_owned(), current));
            }
        }
    }
    for option in options {
        let matches_category = option.get("category").and_then(Value::as_str) == Some(category);
        let matches_id = option.get("id").and_then(Value::as_str) == Some(fallback_id);
        if (matches_category || matches_id)
            && let Some(id) = option.get("id").and_then(Value::as_str)
        {
            let current = option
                .get("currentValue")
                .and_then(Value::as_str)
                .map(str::to_owned);
            return Some((id.to_owned(), current));
        }
    }
    None
}

fn apply_config_options(state: &mut State, options: &[Value]) {
    let model_pref = state.config.model_option.as_deref();
    if let Some((id, current)) = find_option(options, model_pref, "model", "model") {
        state.model_option = Some(id);
        state.current_model = current;
    }
    let effort_pref = state.config.effort_option.as_deref();
    if let Some((id, current)) = find_option(options, effort_pref, "thought_level", "thought_level")
    {
        state.effort_option = Some(id);
        state.current_effort = current;
    }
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
) -> Result<bool, Error> {
    let servers = format_mcp(mcp_servers, state.http_mcp);
    if state.load_session
        && let Some(saved_id) = resume_session
    {
        let load_id = next_id(state);
        let params = json!({
            "sessionId": saved_id,
            "cwd": cwd,
            "mcpServers": servers,
        });
        send_request(process, load_id, "session/load", &params)?;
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
    let params = json!({
        "cwd": cwd,
        "mcpServers": servers,
    });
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
) -> Result<(process::Process, State, bool), Error> {
    let mut process = spawn_process(&config)?;
    let mut state = State {
        accumulated: String::new(),
        active_prompt: None,
        config,
        current_effort: None,
        current_model: None,
        effort_option: None,
        http_mcp: false,
        last_usage: None,
        load_session: false,
        model_option: None,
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
    let capabilities = match init.get("agentCapabilities") {
        Some(value) => value,
        None => &Value::Null,
    };
    state.load_session = capability_bool(capabilities, "loadSession", "load_session");
    state.http_mcp =
        nested_capability_bool(capabilities, "mcpCapabilities", "mcp_capabilities", "http");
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
    let resumed = open_session(&mut process, &mut state, cwd, mcp_servers, resume_session).await?;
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
    if let Some(options) = result.get("configOptions").and_then(Value::as_array) {
        apply_config_options(state, options);
    }
    Ok(())
}

pub async fn apply_selection(
    process: &mut process::Process,
    state: &mut State,
    selection: &Selection,
) -> Result<(), Error> {
    if let Some(option_id) = state.model_option.clone()
        && state.current_model.as_ref() != Some(&selection.model)
    {
        set_option(process, state, &option_id, &selection.model).await?;
        let model = selection.model.clone();
        state.current_model = Some(model);
    }
    if let Some(option_id) = state.effort_option.clone()
        && state.current_effort.as_ref() != Some(&selection.effort)
    {
        set_option(process, state, &option_id, &selection.effort).await?;
        let effort = selection.effort.clone();
        state.current_effort = Some(effort);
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
    instructions: &str,
    items: &[Value],
    note: Option<&Value>,
    completion: Option<&Value>,
) -> Result<(), Error> {
    let restore = mode == "restore";
    let mut blocks = Vec::new();
    if restore && !instructions.is_empty() {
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
    state.active_prompt = Some(id);
    state.accumulated.clear();
    state.last_usage = None;
    state.open_tools.clear();
    let params = json!({
        "sessionId": state.session_id,
        "prompt": prompt,
    });
    send_request(process, id, "session/prompt", &params)
}

fn normalize_usage(value: &Value) -> Option<Value> {
    let source = match value.pointer("/_meta/antigravity/turnUsage") {
        Some(usage) => usage,
        None => value,
    };
    let input = source
        .get("inputTokens")
        .or_else(|| source.get("input_tokens"))
        .and_then(Value::as_u64);
    let output = source
        .get("outputTokens")
        .or_else(|| source.get("output_tokens"))
        .and_then(Value::as_u64);
    let cached = source
        .get("cachedReadTokens")
        .or_else(|| source.get("cached_tokens"))
        .and_then(Value::as_u64);
    let cache_write = source
        .get("cachedWriteTokens")
        .or_else(|| source.get("cache_write_tokens"))
        .and_then(Value::as_u64);
    let (input_tokens, output_tokens) = match (input, output) {
        (Some(input), Some(output)) => (input, output),
        (Some(input), None) => (input, 0),
        (None, _) => {
            let used = value.get("used").and_then(Value::as_u64)?;
            let normalized = json!({
                "input_tokens": used,
                "output_tokens": 0_u64,
            });
            return Some(normalized);
        }
    };
    let normalized = json!({
        "input_tokens": input_tokens,
        "input_tokens_details": {
            "cached_tokens": cached,
            "cache_write_tokens": cache_write,
        },
        "output_tokens": output_tokens,
    });
    Some(normalized)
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
        let text = entry
            .pointer("/content/text")
            .or_else(|| entry.get("text"))
            .and_then(Value::as_str);
        if let Some(value) = text {
            let line = value.to_owned();
            lines.push(line);
        }
    }
    lines.join("\n")
}

fn handle_update(state: &mut State, update: &Value) -> Event {
    let Some(kind) = update
        .get("sessionUpdate")
        .or_else(|| update.get("type"))
        .and_then(Value::as_str)
    else {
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
            state.accumulated.push_str(&delta);
            Event::Text(delta)
        }
        "tool_call" => {
            let Some(call) = update.get("toolCallId").and_then(Value::as_str) else {
                return Event::Ignore;
            };
            let title = update
                .get("title")
                .or_else(|| update.get("kind"))
                .and_then(Value::as_str);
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
            if let Some(usage) = normalize_usage(update) {
                state.last_usage = Some(usage);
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
    let line = process::read(process).await?;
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
        let Some(update) = message.pointer("/params/update") else {
            return Ok(Event::Ignore);
        };
        let event = handle_update(state, update);
        return Ok(event);
    }
    let response_id = message.get("id").and_then(Value::as_u64);
    if response_id.is_some() && response_id == state.active_prompt {
        state.active_prompt = None;
        if let Some(error) = message.get("error") {
            let parsed = parse_error(&state.config, error);
            return Ok(Event::Failed {
                message: parsed.to_string(),
                settled: true,
            });
        }
        let result = match message.get("result") {
            Some(value) => value,
            None => &Value::Null,
        };
        let usage = result
            .get("usage")
            .and_then(normalize_usage)
            .or_else(|| state.last_usage.take());
        let text = std::mem::take(&mut state.accumulated);
        let items = if text.is_empty() {
            Vec::new()
        } else {
            vec![json!({"role": "assistant", "content": text})]
        };
        let session = json!({"id": state.session_id});
        return Ok(Event::Finished {
            items,
            session,
            usage,
        });
    }
    Ok(Event::Ignore)
}
