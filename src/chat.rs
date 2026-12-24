use crate::{
    auth,
    context::{self, Conversation},
    events::{self, Emitter},
    hooks, jobs,
    modules::Extension,
    provider::{self, Backend, Provider},
    runtime::{self, Event, Runtime},
    shell,
    steering::{self, Steering},
    tools::{self, Capability},
};
use eventsource_stream::Eventsource as _;
use futures_util::StreamExt as _;
use serde::Deserialize as _;
use tokio::sync::mpsc;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Auth(#[from] auth::Error),
    #[error("Cancelled by an extension")]
    Cancelled,
    #[error("Subagent request failed: {0}")]
    Delegation(#[from] mpsc::error::SendError<runtime::Action>),
    #[error("Subagent response failed: {0}")]
    DelegationReply(#[from] tokio::sync::oneshot::error::RecvError),
    #[error(transparent)]
    Events(#[from] events::Error),
    #[error("{0}; {1}")]
    ExecutionShutdown(Box<Self>, jobs::ShutdownError),
    #[error("Codex stopped: {0}")]
    Failed(String),
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    #[error("Stream ended before completion")]
    Interrupted,
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("Set OPENAI_API_KEY to use the OpenAI API provider")]
    Key,
    #[error("usage.scm: {0}")]
    Limit(&'static str),
    #[error(transparent)]
    Receiver(#[from] mpsc::error::SendError<Update>),
    #[error("stop.scm: {0}")]
    Reminder(&'static str),

    #[error(transparent)]
    Reserve(#[from] mpsc::error::SendError<()>),

    #[error(transparent)]
    Runtime(#[from] runtime::Error),
    #[error(transparent)]
    Shutdown(#[from] jobs::ShutdownError),
    #[error(transparent)]
    Storage(#[from] crate::sessions::Error),
    #[error(transparent)]
    Stream(#[from] eventsource_stream::EventStreamError<reqwest::Error>),
}

#[derive(Debug, Eq, PartialEq)]
pub enum Update {
    Accepted,
    Failed(String),
    Finished(String),
    Started { arguments: String, name: String },
    Steered(String),
    Text(String),
    Tool(String),
}

pub struct Reply {
    pub metrics: Metrics,
    pub text: String,
}

pub struct Turn<'session> {
    pub context: Option<u32>,
    pub delegation: Option<runtime::Delegation>,
    pub handlers: Option<&'session std::path::Path>,
    pub progress: Option<tokio::sync::watch::Sender<Metrics>>,
    pub registry: &'session jobs::Registry,
    pub steering: Steering,
    pub worker_tools: Option<&'session std::collections::BTreeSet<String>>,
}

#[derive(Clone, Debug, Default)]
pub struct Metrics {
    pub cache: Vec<String>,
    pub context_stop: bool,
    pub five_hour: Option<Window>,
    pub reported: Option<serde_json::Value>,
    pub usage: Option<Usage>,
    pub weekly: Option<Window>,
}

#[derive(Clone, Debug, serde::Deserialize)]
pub struct Usage {
    pub input_tokens: u32,
    pub input_tokens_details: Option<Details>,
}

#[derive(Clone, Debug, serde::Deserialize)]
pub struct Details {
    pub cache_write_tokens: Option<u32>,
    pub cached_tokens: Option<u32>,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Window {
    #[serde(rename = "window_minutes")]
    pub minutes: u32,
    pub reset_at: Option<u64>,
    pub used_percent: f64,
}

#[derive(serde::Deserialize)]
struct Invocation {
    arguments: String,
    call_id: String,
    name: String,
}

#[must_use]
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Cancelled,
    Error,
    Success,
}

#[derive(serde::Deserialize)]
struct Entry {
    data: serde_json::Value,
    namespace: String,
}

#[derive(serde::Deserialize)]
struct Outcome {
    content: String,
    details: Option<String>,
    entries: Vec<Entry>,
    status: Status,
}
#[must_use]
pub fn cache_report(metrics: &Metrics) -> String {
    if metrics.cache.is_empty() {
        return "No completed requests for this turn.".to_owned();
    }
    metrics.cache.join("\n")
}

fn complete(metrics: &mut Metrics, usage: Option<Usage>) {
    metrics.usage = usage;
    let data = metrics.usage.as_ref();
    let details = data.and_then(|item| item.input_tokens_details.as_ref());
    let show = |number: Option<u32>| match number {
        Some(value) => value.to_string(),
        None => "--".to_owned(),
    };
    let input_count = data.map(|item| item.input_tokens);
    let cached = details.and_then(|item| item.cached_tokens);
    let writes = details.and_then(|item| item.cache_write_tokens);
    let input = show(input_count);
    let read = show(cached);
    let written = show(writes);
    let round = metrics.cache.len() + 1;
    metrics.cache.push(format!(
        "Request {round}: input {input}, cached {read}, written {written}"
    ));
}

fn record(runtime: &mut Runtime, metrics: &mut Metrics, window: Window) -> Result<(), Error> {
    match runtime::slot(runtime, window.minutes)? {
        runtime::Slot::Short => metrics.five_hour = Some(window),
        runtime::Slot::Long => metrics.weekly = Some(window),
        runtime::Slot::Ignore => {}
    }
    Ok(())
}

fn header<T>(headers: &reqwest::header::HeaderMap, key: &str) -> Result<Option<T>, Error>
where
    T: std::str::FromStr,
{
    let Some(value) = headers.get(key) else {
        return Ok(None);
    };
    let text = value.to_str().map_err(|error| {
        let reason = format!("Invalid {key}: {error}");
        Error::Failed(reason)
    })?;
    let Ok(number) = text.parse() else {
        let reason = format!("Invalid number in {key}");
        let failure = Error::Failed(reason);
        return Err(failure);
    };
    let parsed = Some(number);
    Ok(parsed)
}

fn update_window(
    runtime: &mut Runtime,
    metrics: &mut Metrics,
    headers: &reqwest::header::HeaderMap,
    [duration, percent, reset]: [String; 3],
) -> Result<(), Error> {
    if let Some(minutes) = header(headers, &duration)?
        && let Some(used_percent) = header(headers, &percent)?
    {
        let mut window = Window {
            minutes,
            reset_at: None,
            used_percent,
        };
        match header(headers, &reset) {
            Ok(timestamp) => window.reset_at = timestamp,
            Err(error) => tracing::warn!(%error),
        }
        record(runtime, metrics, window)?;
    }
    Ok(())
}

async fn post(
    request: reqwest::RequestBuilder,
    body: &serde_json::Value,
) -> Result<reqwest::Response, Error> {
    let reply = request
        .header("Accept", "text/event-stream")
        .json(body)
        .send()
        .await?;
    Ok(reply)
}

async fn reminder(
    input: &Conversation,
    handlers: Option<&std::path::Path>,
) -> Result<Option<serde_json::Value>, Error> {
    let Some(count) = input.last_input_tokens else {
        return Ok(None);
    };
    let amount = count.to_string();
    let args = [amount.as_str()];
    let file = handlers.map(|path| path.with_file_name("stop.scm"));
    let path = file.as_deref();
    let message = hooks::policy(path, Extension::Stop, "on-stop", &args)
        .await
        .map_err(Error::Reminder)?;
    let note = message.map(|content| serde_json::json!({"role":"developer","content":content}));
    Ok(note)
}

async fn request(
    runtime: &mut Runtime,
    client: &reqwest::Client,
    local_port: Option<u16>,
    provider: &Provider,
    input: &Conversation,
    reminder: Option<&serde_json::Value>,
    completion: Option<&serde_json::Value>,
) -> Result<reqwest::Response, Error> {
    // Keep the prefix identical as ordinary turns and tool results are appended.
    let omitted = format!("{:?}", input.omitted);
    let instructions = runtime::instructions(runtime, omitted, &input.instructions.prompt)?;
    let mut working = context::working(input);
    if let Some(note) = reminder
        && let Some(index) = working
            .iter()
            .rposition(|item| item.get("role").and_then(serde_json::Value::as_str) == Some("user"))
    {
        working.insert(index, note);
    }
    working.extend(completion);
    let key = input.cache_key.as_deref().filter(|value| {
        !value.is_empty()
            && value.len() <= 64
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    });
    let mut replay = Vec::new();
    for item in working {
        let entry = if item.get("type").and_then(serde_json::Value::as_str) == Some("tool_result") {
            let wire = runtime::normalize::<serde_json::Value>(runtime, "session-replay", item)?;
            std::borrow::Cow::Owned(wire)
        } else {
            std::borrow::Cow::Borrowed(item)
        };
        replay.push(entry);
    }
    let serialized = serde_json::to_string(&replay)?;
    let body = runtime::body(runtime, provider, &instructions, serialized, key)?;
    dispatch(runtime, client, local_port, provider, key, &body).await
}

async fn dispatch(
    runtime: &mut Runtime,
    client: &reqwest::Client,
    local_port: Option<u16>,
    provider: &Provider,
    key: Option<&str>,
    body: &serde_json::Value,
) -> Result<reqwest::Response, Error> {
    let (session, refresh) = runtime::transport(runtime, provider)?;
    let session_headers = |builder: reqwest::RequestBuilder| match (session, key) {
        (true, Some(value)) => builder
            .header("session-id", value)
            .header("thread-id", value),
        _ => builder,
    };
    let reply = if let Some(port) = local_port {
        let builder = client.post(format!("http://127.0.0.1:{port}/codex/responses"));
        let authenticated = session_headers(builder);
        post(authenticated, body).await?
    } else if provider.backend == Backend::OpenAi {
        let token = match crate::config::api_key() {
            Ok(value) if !value.trim().is_empty() => value,
            Ok(_) | Err(_) => return Err(Error::Key),
        };
        let builder = client
            .post("https://api.openai.com/v1/responses")
            .bearer_auth(token);
        post(builder, body).await?
    } else {
        let builder = auth::codex(client, false).await?;
        let authenticated = session_headers(builder);
        let first = post(authenticated, body).await?;
        if refresh && first.status() == reqwest::StatusCode::UNAUTHORIZED {
            let retry = auth::codex(client, true).await?;
            let refreshed = session_headers(retry);
            post(refreshed, body).await?
        } else {
            first
        }
    };
    let success = reply.error_for_status()?;
    Ok(success)
}

async fn stream(
    runtime: &mut Runtime,
    reply: reqwest::Response,
    metrics: &mut Metrics,
    output: &mpsc::Sender<Update>,
    history: &mut Vec<serde_json::Value>,
) -> Result<Vec<serde_json::Value>, Error> {
    let index = history.len();
    let headers = reply.headers();
    let groups: Vec<[String; 3]> = runtime::adapter(runtime, "quota-headers", vec![])?;
    for group in groups {
        if let Err(error) = update_window(runtime, metrics, headers, group) {
            tracing::warn!(%error);
        }
    }
    let capture = std::env::var_os("PANK_CAPTURE_RESPONSE").map(|name| {
        (
            std::path::PathBuf::from(name),
            crate::fixture::quota(headers),
        )
    });
    let mut windows = None;
    let mut events = reply.bytes_stream().eventsource();
    loop {
        let event = events.next().await.ok_or(Error::Interrupted)??;
        match runtime::event(runtime, &event.data)? {
            Event::Delta { delta } => {
                if !delta.is_empty() {
                    if history.len() == index {
                        history.push(serde_json::json!({"role":"assistant","content":""}));
                    }
                    let Some(serde_json::Value::String(text)) =
                        history.last_mut().and_then(|item| item.get_mut("content"))
                    else {
                        return Err(Error::Interrupted);
                    };
                    text.push_str(&delta);
                }
                let text = Update::Text(delta);
                output.send(text).await?;
            }
            Event::Completed { response } => {
                if let Some((path, quota)) = capture {
                    let counts = response.usage.as_ref();
                    if let Err(error) = crate::fixture::save(&path, quota, windows, counts).await {
                        tracing::warn!(%error,"Cannot save response fixture");
                    }
                }
                metrics.reported.clone_from(&response.usage);
                match response.usage.map(Usage::deserialize).transpose() {
                    Ok(usage) => complete(metrics, usage),
                    Err(error) => {
                        tracing::warn!(%error,"Invalid optional usage");
                        complete(metrics, None);
                    }
                }
                let items = response
                    .output
                    .iter()
                    .map(|item| runtime::normalize(runtime, "normalize-item", item))
                    .collect::<Result<Vec<_>, _>>()?;
                break Ok(items);
            }
            Event::Limits { rate_limits } => {
                if capture.is_some() {
                    let sanitized = crate::fixture::limits(&rate_limits);
                    windows = Some(sanitized);
                }
                let paths: Vec<String> = runtime::adapter(runtime, "quota-paths", vec![])?;
                for path in paths {
                    if let Some(value) = rate_limits.pointer(&path)
                        && let Ok(window) = Window::deserialize(value)
                    {
                        record(runtime, metrics, window)?;
                    }
                }
            }
            Event::Failure { message } => {
                let failure = Error::Failed(message);
                break Err(failure);
            }
            Event::Failed { response } => {
                let message = response.to_string();
                let failure = Error::Failed(message);
                break Err(failure);
            }
            Event::Metadata => {}
        }
    }
}

// Usage is queried on demand instead of mutating the cacheable instructions.
pub async fn usage_report(
    input: &Conversation,
    metrics: &Metrics,
    handlers: Option<&std::path::Path>,
) -> String {
    let summary = context::report(input);
    let count = match &metrics.usage {
        None => String::new(),
        Some(usage) => usage.input_tokens.to_string(),
    };
    let requests = cache_report(metrics);
    let args = [summary.as_str(), &count, &requests];
    let file = handlers.map(|path| path.with_file_name("usage.scm"));
    let path = file.as_deref();
    match hooks::policy(path, Extension::Usage, "usage-report", &args).await {
        Ok(Some(report)) => report,
        other => format!("usage.scm: {other:?}"),
    }
}

pub async fn preview(directory: Option<&std::path::Path>, state: &str) -> String {
    let Some(directory) = directory else {
        return "Preview requires an interactive session".to_owned();
    };
    let path = directory.join("preview.scm");
    let args = [state];
    let file = path.as_path();
    let source = Some(file);
    match hooks::policy(source, Extension::Preview, "render-preview", &args).await {
        Ok(Some(card)) => card,
        Ok(None) => "Choose pending, running, failure or monitoring-error".to_owned(),
        Err(reason) => format!("preview.scm: {reason}"),
    }
}

fn outcome(content: String, success: bool) -> Outcome {
    let status = if success {
        Status::Success
    } else {
        Status::Error
    };
    Outcome {
        content,
        details: None,
        status,
        entries: Vec::new(),
    }
}

fn tool_update(result: &Outcome) -> Update {
    let copy = match &result.details {
        Some(detail) => detail.clone(),
        None => result.content.clone(),
    };
    match result.status {
        Status::Success => Update::Finished(copy),
        Status::Error | Status::Cancelled => Update::Failed(copy),
    }
}

async fn extension_tool(emitter: &Emitter, call: &Invocation) -> Outcome {
    let name = call.name.clone();
    let arguments = call.arguments.clone();
    let failure = match events::call(emitter, name, arguments).await {
        Ok(Ok(text)) => return outcome(text, true),
        Ok(Err(reason)) => reason,
        Err(error) => error.to_string(),
    };
    outcome(format!("Tool failed: {failure}"), false)
}

async fn native_tool(
    emitter: &Emitter,
    action: Option<&Capability>,
    call: &Invocation,
    handlers: Option<&std::path::Path>,
) -> Outcome {
    let arguments = call.arguments.as_str();
    let result = match action {
        Some(Capability::Read) => tools::execute("read", arguments).await,
        Some(Capability::Write) => tools::execute("write", arguments).await,
        Some(Capability::Shell) => {
            let file = handlers.map(|path| path.with_file_name("agent.scm"));
            let path = file.as_deref();
            match shell::run(path, arguments).await {
                Ok((text, success)) => return outcome(text, success),
                Err(error) => {
                    let failure = tools::Error::Shell(error);
                    Err(failure)
                }
            }
        }
        Some(Capability::Edit) => tools::execute("edit", arguments).await,
        Some(Capability::Codemode) => tools::execute("codemode", arguments).await,
        Some(Capability::Extension) => return extension_tool(emitter, call).await,
        _ => Err(tools::Error::Registry),
    };
    match result {
        Ok(text) => outcome(text, true),
        Err(error) => {
            let mut failure = outcome(format!("Tool failed: {error}"), false);
            if matches!(error, tools::Error::Shell(shell::Error::Cancelled)) {
                failure.status = Status::Cancelled;
            }
            failure
        }
    }
}

async fn override_tool(
    runtime: &Runtime,
    handlers: Option<&std::path::Path>,
    call: &Invocation,
    input: &mut Conversation,
) -> Result<Option<Outcome>, Error> {
    if let Some(sender) = runtime::channel(runtime, &call.name) {
        let arguments = call.arguments.clone();
        let (reply, response) = tokio::sync::oneshot::channel();
        let action = (arguments, sender.limit, reply);
        sender.sender.send(action).await?;
        let result = match response.await? {
            Ok(text) => outcome(text, true),
            Err(text) => outcome(text, false),
        };
        let forwarded = Some(result);
        return Ok(forwarded);
    }
    if runtime::capability(runtime, &call.name).is_none() {
        let failure = outcome(format!("Tool failed: unknown tool {}", call.name), false);
        let response = Some(failure);
        return Ok(response);
    }
    if handlers.is_none() {
        return Ok(None);
    }
    let entries = crate::sessions::namespaces(input)?;
    let args = [call.name.as_str(), call.arguments.as_str(), &entries];
    let mut result: Outcome =
        match hooks::policy(handlers, Extension::Tools, "invoke-session-tool", &args).await {
            Ok(None) => return Ok(None),
            Ok(Some(raw)) => serde_json::from_str(&raw)?,
            Err(error) => outcome(format!("Tool failed: tools.scm: {error}"), false),
        };
    for entry in result.entries.drain(..) {
        crate::sessions::extension(input, &entry.namespace, &entry.data)?;
    }
    let response = Some(result);
    Ok(response)
}
async fn job_outcome(
    registry: &jobs::Registry,
    path: Option<&std::path::Path>,
    request: &str,
) -> Outcome {
    match jobs::workflow(registry, path, "tool", request).await {
        Ok(text) => outcome(text, true),
        Err(error) => {
            let text = error.to_string();
            outcome(text, false)
        }
    }
}

async fn run(
    runtime: &mut Runtime,
    call: Invocation,
    handlers: Option<&std::path::Path>,
    registry: &jobs::Registry,
    metrics: &Metrics,
    input: &mut Conversation,
    output: &mpsc::Sender<Update>,
) -> Result<(serde_json::Value, Outcome), Error> {
    let started = Update::Started {
        arguments: call.arguments.clone(),
        name: call.name.clone(),
    };
    output.send(started).await?;
    let action = runtime::capability(runtime, &call.name);
    let replacement = override_tool(runtime, handlers, &call, input).await?;
    let result = if let Some(text) = replacement {
        let event = Update::Tool(format!("{}: tools.scm", call.name));
        output.send(event).await?;
        text
    } else if matches!(action, Some(Capability::Preview)) {
        let arguments: serde_json::Value = serde_json::from_str(&call.arguments)?;
        let state = arguments.get("state").and_then(serde_json::Value::as_str);
        let directory = handlers.and_then(std::path::Path::parent);
        let card = match state {
            Some(value) => preview(directory, value).await,
            None => "Expected preview state".to_owned(),
        };
        let copy = card.clone();
        let label = Update::Tool(copy);
        output.send(label).await?;
        let valid = state.is_some();
        outcome(card, valid)
    } else if matches!(action, Some(Capability::Jobs)) {
        let running = jobs::running(registry).await;
        let request = runtime::job_request(runtime, call.arguments, running)?;
        let file = handlers.map(|path| path.with_file_name("agent.scm"));
        let path = file.as_deref();
        let result = job_outcome(registry, path, &request).await;
        let label = Update::Tool(call.name);
        output.send(label).await?;
        result
    } else if matches!(action, Some(Capability::Usage)) {
        let label = Update::Tool(call.name);
        output.send(label).await?;
        let report = usage_report(input, metrics, handlers).await;
        outcome(report, true)
    } else if matches!(action, Some(Capability::Selection)) {
        let (notice, valid) = context::select_tool(input, &call.arguments);
        let copy = notice.clone();
        let label = Update::Tool(copy);
        output.send(label).await?;
        outcome(notice, valid)
    } else {
        let name = call.name.clone();
        let label = Update::Tool(name);
        output.send(label).await?;
        let emitter = jobs::emitter(registry);
        native_tool(emitter, action, &call, handlers).await
    };
    let finished = tool_update(&result);

    output.send(finished).await?;
    let args = vec![
        serde_json::to_string(&call.call_id)?,
        serde_json::to_string(&result.content)?,
    ];
    let item = runtime::adapter(runtime, "tool-output", args)?;
    Ok((item, result))
}

#[tracing::instrument(skip_all)]
pub async fn send(
    client: &reqwest::Client,
    local_port: Option<u16>,
    provider: &Provider,
    input: &mut Conversation,
    output: &mpsc::Sender<Update>,
) -> Result<Metrics, Error> {
    let registry = jobs::Registry::default();
    let steering = Steering::default();
    let turn = Turn {
        context: None,
        delegation: None,
        worker_tools: None,
        handlers: None,
        progress: None,
        registry: &registry,
        steering,
    };
    let result = send_with_handlers(client, local_port, provider, input, output, turn).await;
    let shutdown = jobs::shutdown(&registry).await;
    let outcomes = (result, shutdown);
    match outcomes {
        (outcome, Ok(())) => outcome,
        (Ok(_), Err(error)) => {
            let failure = Error::Shutdown(error);
            Err(failure)
        }
        (Err(error), Err(cleanup)) => {
            let execution = Box::new(error);
            let failure = Error::ExecutionShutdown(execution, cleanup);
            Err(failure)
        }
    }
}

async fn context_stop(
    directory: Option<&std::path::Path>,
    metrics: &Metrics,
    added: &[serde_json::Value],
    context: Option<u32>,
) -> Result<bool, Error> {
    let Some(usage) = &metrics.usage else {
        return Ok(false);
    };
    let file = directory.map(|root| root.join("usage.scm"));
    let path = file.as_deref();
    let tokens = usage.input_tokens.to_string();
    let bytes = added
        .iter()
        .map(|item| item.to_string().len())
        .sum::<usize>()
        .to_string();
    let window = match context {
        Some(size) => size.to_string(),
        None => String::new(),
    };
    let args = [tokens.as_str(), &bytes, &window];
    let action = hooks::policy(path, Extension::Usage, "worker-limit", &args)
        .await
        .map_err(Error::Limit)?;
    Ok(action.as_deref() == Some("stop"))
}

async fn report_accepted(
    progress: Option<&tokio::sync::watch::Sender<Metrics>>,
    output: &mpsc::Sender<Update>,
) -> Result<(), Error> {
    if progress.is_some() {
        output.send(Update::Accepted).await?;
    }
    Ok(())
}

async fn deliver_steering(
    emitter: &Emitter,
    input: &mut Conversation,
    output: &mpsc::Sender<Update>,
    queue: &Steering,
) -> Result<(), Error> {
    let permit = output.reserve().await?;
    let mut delivered = None;
    steering::pop(queue, |message| {
        let user = serde_json::json!({"role":"user","content":message});
        input.history.push(user);
        let text = message.clone();
        delivered = Some(text);
        let event = Update::Steered(message);
        permit.send(event);
    });
    if let Some(text) = delivered {
        announce(emitter, "user", text);
    }
    Ok(())
}

async fn round_text(
    items: &[serde_json::Value],
    streamed: &[serde_json::Value],
    output: &mpsc::Sender<Update>,
    worker: bool,
) -> Result<String, Error> {
    if worker && items.is_empty() {
        let text = completed_text(streamed);
        return Ok(text);
    }
    let text = completed_text(items);
    if streamed.is_empty() && !text.is_empty() {
        let copy = text.clone();
        let update = Update::Text(copy);
        output.send(update).await?;
    }
    Ok(text)
}

fn completed_text(items: &[serde_json::Value]) -> String {
    let mut text = String::new();
    for item in items {
        if item.get("role").and_then(serde_json::Value::as_str) != Some("assistant") {
            continue;
        }
        match item.get("content") {
            Some(serde_json::Value::String(value)) => text.push_str(value),
            Some(serde_json::Value::Array(parts)) => {
                for part in parts {
                    if let Some(value) = part.get("text").and_then(serde_json::Value::as_str) {
                        text.push_str(value);
                    }
                }
            }
            _ => {}
        }
    }
    text
}

async fn check_delivery(worker: bool, registry: &jobs::Registry) -> Result<(), Error> {
    if worker {
        let failures = jobs::take_worker_failures(registry).await;
        if !failures.is_empty() {
            let reason = failures.join("; ");
            let failure = Error::Failed(reason);
            return Err(failure);
        }
    }
    Ok(())
}

async fn job_messages(
    registry: &jobs::Registry,
    steering: &Steering,
    input: &mut Conversation,
    output: &mpsc::Sender<Update>,
) -> Result<usize, Error> {
    tokio::select! {
        () = steering::ready(steering) => {
            let emitter = jobs::emitter(registry);
            deliver_steering(emitter, input, output, steering).await?;
            Ok(1)
        }
        () = jobs::wait_for_delivery(registry) => {
            let pending = jobs::pending(registry).await;
            Ok(usize::from(pending.is_some()))
        }
    }
}
fn completion_notice(
    runtime: &mut Runtime,
    notices: Option<&(u64, String)>,
) -> Result<Option<serde_json::Value>, Error> {
    if let Some((_, report)) = notices {
        let content = runtime::job_notice(runtime, report)?;
        let item = serde_json::json!({"role":"developer","content":content});
        let message = Some(item);
        return Ok(message);
    }
    Ok(None)
}
async fn scheduled(
    emitter: &Emitter,
    runtime: &mut Runtime,
    calls: &mut std::collections::VecDeque<Invocation>,
    waiting: usize,
    steering: &Steering,
    input: &mut Conversation,
    output: &mpsc::Sender<Update>,
) -> Result<Option<Invocation>, Error> {
    let remaining = calls.len();
    let next = runtime::schedule(runtime, remaining, waiting)?;
    let invalid = runtime::Error::Action("schedule");
    let call = match next {
        runtime::Schedule::First => calls.pop_front(),
        runtime::Schedule::Last => calls.pop_back(),
        runtime::Schedule::Steer if waiting > 0 => {
            deliver_steering(emitter, input, output, steering).await?;
            return Ok(None);
        }
        runtime::Schedule::Steer => None,
    }
    .ok_or(invalid)?;
    let scheduled_call = Some(call);
    Ok(scheduled_call)
}
#[tracing::instrument(skip_all)]
pub async fn send_with_handlers(
    client: &reqwest::Client,
    local_port: Option<u16>,
    provider: &Provider,
    input: &mut Conversation,
    output: &mpsc::Sender<Update>,
    turn: Turn<'_>,
) -> Result<Metrics, Error> {
    let reply = run_turn(client, local_port, provider, input, output, turn).await?;
    Ok(reply.metrics)
}

fn record_round(
    runtime: &mut Runtime,
    input: &mut Conversation,
    provider: &Provider,
    metrics: &Metrics,
    start: usize,
    mut items: Vec<serde_json::Value>,
    worker: bool,
) -> Result<Vec<Invocation>, Error> {
    let mut calls = Vec::new();
    if !worker || !items.is_empty() {
        input.history.truncate(start);
        for (offset, item) in items.iter().enumerate() {
            if let Some(call) =
                runtime::normalize::<Option<serde_json::Value>>(runtime, "invocation", item)?
            {
                let record = runtime::normalize(runtime, "session-call", &call)?;
                let invocation = serde_json::from_value(call)?;
                calls.push(invocation);
                input.journal.records.insert(start + offset, record);
            }
        }
        input.history.append(&mut items);
    }
    let backend = provider::identifier(provider);
    let level = provider::thinking_text(&provider.effort);
    input.journal.events.push(serde_json::json!({"type":"request","provider":backend,"model":provider.model,"thinkingLevel":level,"usage":metrics.reported}));
    if let Some(usage) = &metrics.usage {
        input.last_input_tokens = Some(usage.input_tokens);
    }
    Ok(calls)
}

fn announce(emitter: &Emitter, role: &'static str, text: String) {
    if !text.is_empty() {
        let message = events::Event::Message { role, text };
        events::emit(emitter, &message);
    }
}

fn announce_submission(emitter: &Emitter, input: &Conversation) {
    let mut submitted = input
        .history
        .iter()
        .rev()
        .take_while(|item| item.get("role").and_then(serde_json::Value::as_str) == Some("user"))
        .filter_map(|item| item.get("content").and_then(serde_json::Value::as_str))
        .collect::<Vec<_>>();
    submitted.reverse();
    for text in submitted {
        let message = text.to_owned();
        announce(emitter, "user", message);
    }
}

async fn execute(
    runtime: &mut Runtime,
    call: Invocation,
    handlers: Option<&std::path::Path>,
    registry: &jobs::Registry,
    metrics: &Metrics,
    input: &mut Conversation,
    output: &mpsc::Sender<Update>,
) -> Result<(), Error> {
    let emitter = jobs::emitter(registry);
    let id = call.call_id.clone();
    let tool = call.name.clone();
    let arguments = match serde_json::from_str(&call.arguments) {
        Ok(parsed) => parsed,
        Err(error) => {
            tracing::debug!(%error);
            call.arguments.as_str().into()
        }
    };
    let started = events::Event::ToolStart {
        arguments,
        call: id.clone(),
        tool: tool.clone(),
    };
    events::emit(emitter, &started);
    let clock = std::time::Instant::now();
    let (result, content) = run(runtime, call, handlers, registry, metrics, input, output).await?;
    let duration = clock.elapsed().as_millis();
    let args = vec![
        serde_json::to_string(&id)?,
        serde_json::to_string(&content.content)?,
        duration.to_string(),
        serde_json::to_string(&content.status)?,
        serde_json::to_string(&content.details)?,
    ];
    let record = runtime::adapter(runtime, "session-result", args)?;
    let index = input.history.len();
    input.journal.records.insert(index, record);
    input.history.push(result);
    crate::sessions::flush(input, false).await?;
    let ended = events::Event::ToolEnd {
        call: id,
        output: content.content,
        status: serde_json::to_value(&content.status)?,
        tool,
    };
    events::emit(emitter, &ended);
    Ok(())
}

async fn run_calls(
    runtime: &mut Runtime,
    invocations: Vec<Invocation>,
    handlers: Option<&std::path::Path>,
    registry: &jobs::Registry,
    (metrics, steering): (&Metrics, &Steering),
    input: &mut Conversation,
    output: &mpsc::Sender<Update>,
) -> Result<usize, Error> {
    let emitter = jobs::emitter(registry);
    let mut calls = std::collections::VecDeque::from(invocations);
    let mut messages = 0;
    let mut pending = None;
    loop {
        let waiting = if let Some(remaining) = pending {
            remaining
        } else {
            events::settle(emitter).await?;
            steering::waiting(steering)
        };
        if calls.is_empty() && waiting == 0 {
            return Ok(messages);
        }
        let next = scheduled(
            emitter, runtime, &mut calls, waiting, steering, input, output,
        );
        let Some(call) = next.await? else {
            messages += 1;
            pending = Some(waiting - 1);
            continue;
        };
        execute(runtime, call, handlers, registry, metrics, input, output).await?;
        pending = None;
    }
}

const fn interruption(error: &Error) -> events::Outcome {
    if matches!(error, Error::Cancelled) {
        return events::Outcome::Cancelled;
    }
    events::Outcome::Error
}

pub async fn run_turn(
    client: &reqwest::Client,
    local_port: Option<u16>,
    provider: &Provider,
    input: &mut Conversation,
    output: &mpsc::Sender<Update>,
    turn: Turn<'_>,
) -> Result<Reply, Error> {
    let emitter = jobs::emitter(turn.registry);
    events::select_model(emitter, provider);
    let running = events::begin_turn(emitter);
    announce_submission(emitter, input);
    let result = tokio::select! {
        result = converse(client, local_port, provider, input, output, turn) => result,
        () = events::cancelled(emitter) => Err(Error::Cancelled),
    };
    let outcome = match &result {
        Ok(_) => events::Outcome::Done,
        Err(error) => interruption(error),
    };
    events::end_turn(running, outcome);
    result
}

async fn converse(
    client: &reqwest::Client,
    local_port: Option<u16>,
    provider: &Provider,
    input: &mut Conversation,
    output: &mpsc::Sender<Update>,
    turn: Turn<'_>,
) -> Result<Reply, Error> {
    let steering = turn.steering;
    let handlers = turn.handlers;
    let registry = turn.registry;
    let mut metrics = Metrics::default();
    let directory = handlers.and_then(std::path::Path::parent);
    let emitter = jobs::emitter(registry);
    events::settle(emitter).await?;
    let runtime = &mut runtime::runtime(directory).await?;
    let extensions = events::tools(emitter).await?;
    runtime::extend(runtime, extensions)?;
    match (turn.worker_tools, turn.delegation) {
        (Some(names), _) => runtime::restrict(runtime, names)?,
        (None, Some(channel)) => runtime::delegate(runtime, channel)?,
        (None, None) => {}
    }
    let note = reminder(input, handlers).await?;
    let worker = turn.worker_tools.is_some();
    let text = loop {
        check_delivery(worker, registry).await?;
        let notices = jobs::pending(registry).await;
        let notice = notices.as_ref();
        let completion = completion_notice(runtime, notice)?;
        let stop = note.as_ref();
        let notification = completion.as_ref();
        let reply = request(
            runtime,
            client,
            local_port,
            provider,
            input,
            stop,
            notification,
        )
        .await?;
        let progress = turn.progress.as_ref();
        report_accepted(progress, output).await?;
        let start = input.history.len();
        let history = &mut input.history;
        let items = stream(runtime, reply, &mut metrics, output, history).await?;
        let end = input.history.len();
        let streamed = input.history.get(start..end).ok_or(Error::Interrupted)?;
        let reply_text = round_text(&items, streamed, output, worker).await?;
        let calls = record_round(runtime, input, provider, &metrics, start, items, worker)?;
        let spoken = reply_text.clone();
        announce(emitter, "assistant", spoken);
        if let Some((through, _)) = notices {
            jobs::acknowledge(registry, through).await;
        }
        if let Some(channel) = &turn.progress {
            channel.send_modify(|current| current.clone_from(&metrics));
        }
        if !calls.is_empty() {
            crate::sessions::flush(input, false).await?;
        }
        let count = calls.len();
        let context = (&metrics, &steering);
        let mut messages =
            run_calls(runtime, calls, handlers, registry, context, input, output).await?;
        let added = input.history.get(start..).ok_or(Error::Interrupted)?;
        if worker && context_stop(directory, &metrics, added, turn.context).await? {
            metrics.context_stop = true;
            break reply_text;
        }
        if worker && count == 0 && messages == 0 {
            messages = job_messages(registry, &steering, input, output).await?;
        }
        match runtime::round_action(runtime, count, messages)? {
            runtime::Round::Continue => {}
            runtime::Round::Finish => break reply_text,
        }
    };
    check_delivery(worker, registry).await?;
    let reply = Reply { metrics, text };
    Ok(reply)
}
