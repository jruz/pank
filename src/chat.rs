use crate::{
    agent, archive,
    context::{self, Conversation},
    delay::Delay,
    diagnostics::{self, Diagnosis, Failure, Stage},
    events::{self, Emitter},
    handoff, javascript, jobs,
    operation::{Calls, Change, Operations, Status},
    pause,
    process::{self, Guard},
    provider::Provider,
    requests::{self, Record},
    retry,
    runtime::{self, Activity, Event, Runtime, UsageLimit},
    shell, silence,
    steering::{self, Steering},
    tools::{self, Capability},
    transport,
};
use eventsource_stream::Eventsource as _;
use futures_util::{StreamExt as _, TryStreamExt as _};
use pank_gleam::contracts::{context::Event as ContextEvent, provider::Reply as ProviderReply};
use serde::Deserialize as _;
use std::time;
use tokio::sync::mpsc;
use tracing::Instrument as _;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Agent(#[from] agent::Error),
    #[error(transparent)]
    Archive(#[from] archive::Error),
    #[error("Cancelled by an extension")]
    Cancelled,
    #[error(transparent)]
    Clock(#[from] time::SystemTimeError),
    #[error("{0}")]
    Context(String),
    #[error("Subagent request failed: {0}")]
    Delegation(#[from] mpsc::error::SendError<runtime::Action>),
    #[error("Subagent response failed: {0}")]
    DelegationReply(#[from] tokio::sync::oneshot::error::RecvError),
    #[error(transparent)]
    Events(#[from] events::Error),
    #[error("{0}; {1}")]
    ExecutionShutdown(Box<Self>, jobs::ShutdownError),
    #[error("{} stopped: {}", .0, .1.message)]
    Failed(String, Rejection),
    #[error(transparent)]
    Handoff(#[from] handoff::Error),
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    #[error("Stream ended before completion")]
    Interrupted,
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("Cannot schedule the resume: {0}")]
    Pause(#[from] jiff::Error),
    #[error("PLAN.md: {0}")]
    Plan(#[from] std::io::Error),
    #[error("Invalid quota header {0}")]
    Quota(String),
    #[error("Cannot schedule a retry: {0}")]
    Random(#[from] getrandom::Error),
    #[error(transparent)]
    Receiver(#[from] mpsc::error::SendError<Update>),
    #[error("{message}")]
    Refused { message: String },
    #[error("{}", .0.message)]
    Rejected(Rejection, reqwest::StatusCode, Option<u32>),
    #[error(transparent)]
    Reminder(#[from] crate::stop::Error),

    #[error(transparent)]
    Reserve(#[from] mpsc::error::SendError<()>),

    #[error(transparent)]
    Runtime(#[from] runtime::Error),
    #[error(transparent)]
    Shutdown(#[from] jobs::ShutdownError),
    #[error(transparent)]
    Silent(#[from] silence::Exceeded),
    #[error(transparent)]
    Storage(#[from] crate::sessions::Error),
    #[error(transparent)]
    Stream(#[from] eventsource_stream::EventStreamError<reqwest::Error>),
    #[error("{provider} stopped: {message}")]
    StreamRejected { provider: String, message: String },
    #[error(transparent)]
    Transport(#[from] transport::Error),
    #[error("Subagent stopped: {0}")]
    Undelivered(String),
    #[error("HTTP {status}: {source}")]
    Unexplained {
        source: Box<Self>,
        status: reqwest::StatusCode,
    },
}

#[derive(Debug, Eq, PartialEq)]
pub enum Update {
    Accepted,
    Discarded(Vec<String>),
    Edited {
        call: String,
        output: String,
        lines: Vec<pank_gleam::contracts::chat::EditLine>,
    },
    Failed {
        call: String,
        output: String,
    },
    Finished {
        call: String,
        output: String,
    },
    MessageEnd,
    MessageStart,
    MessageUpdate(String),
    Notice(String),
    Progress(Change),
    Reasoning(bool),
    Resumed,
    Started {
        arguments: String,
        call: String,
        name: String,
    },
    Steered(String),
    SteeredCards(Vec<pank_gleam::contracts::chat::Node>),
    Switched(Box<Provider>),
    Tool {
        call: String,
        label: String,
    },
    Waiting(Delay),
}

pub struct Reply {
    pub metrics: Metrics,
    pub revision: Option<crate::review::Observation>,
    pub text: String,
}

#[derive(Clone, Copy)]
pub struct Policy {
    pub response_timeout: Option<time::Duration>,
    pub resume: bool,
    pub retries: u32,
    pub strategy: crate::edit::Strategy,
}

pub enum Agent<'session> {
    Delegated(&'session std::collections::BTreeSet<String>),
    Main(Option<runtime::Delegation>),
    Standalone(&'session std::collections::BTreeSet<String>),
}

pub struct Turn<'session> {
    pub agent: Agent<'session>,
    pub context: std::num::NonZeroU32,
    pub handlers: Option<&'session std::path::Path>,
    pub origin: events::TurnOrigin,
    pub progress: Option<tokio::sync::watch::Sender<Metrics>>,
    pub refresh_min_tokens: u32,
    pub registry: &'session jobs::Registry,
    pub steering: Steering,
}

#[derive(Clone, Debug, Default)]
pub struct Metrics {
    pub cache: Vec<Record>,
    pub five_hour: Option<Window>,
    pub missed: bool,
    pub reported: Option<serde_json::Value>,
    pub usage: Option<Usage>,
    pub weekly: Option<Window>,
}

pub type Usage = requests::Usage;

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Window {
    #[serde(rename = "window_minutes")]
    pub minutes: u32,
    pub reset_at: Option<u64>,
    pub used_percent: f64,
}

#[derive(Debug, serde::Deserialize)]
pub struct Rejection {
    limit: Option<UsageLimit>,
    message: String,
}

struct Link<'turn> {
    client: &'turn reqwest::Client,
    local_port: Option<u16>,
    output: &'turn mpsc::Sender<Update>,
    provider: &'turn Provider,
    response_timeout: Option<time::Duration>,
    resume: bool,
    retries: u32,
}

#[derive(Clone, Copy)]
struct Notes<'turn> {
    completion: Option<&'turn serde_json::Value>,
    reminder: Option<&'turn serde_json::Value>,
    started: time::Instant,
}

enum Projection {
    Latest(Option<String>),
    Role(handoff::Projection),
    Transcript,
}

enum Source {
    Http(reqwest::Response),
    Process,
}

struct Assembled {
    restriction: Option<String>,
    runtime: Runtime,
}

struct Round {
    items: Vec<serde_json::Value>,
    session: Option<serde_json::Value>,
}

struct Rejected {
    observed: Option<u64>,
    rejections: u32,
    resets_at: u64,
}

enum Wake {
    Renewed,
    Reset,
    Steered,
    Switched(events::Choice),
}

enum Completion {
    Finished(Round, Record),
    Steered,
    Switched(events::Choice),
}

struct Session<'script> {
    input: &'script mut Conversation,
    runtime: &'script mut Runtime,
}

struct Dispatch<'script> {
    metrics: &'script Metrics,
    observer: Option<crate::experiment::Recorder>,
    session: tokio::sync::Mutex<Session<'script>>,
    turn: &'script Turn<'script>,
}

#[derive(serde::Deserialize)]
struct Invocation {
    arguments: String,
    call_id: String,
    name: String,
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
    #[serde(skip)]
    diff: Vec<pank_gleam::contracts::chat::EditLine>,
    entries: Vec<Entry>,
    #[serde(skip)]
    images: Vec<crate::images::Image>,
    status: Status,
}

pub async fn cache_report(
    records: &[Record],
    restored: usize,
    handlers: Option<&std::path::Path>,
) -> String {
    let rows = requests::view(records, restored);
    let event = ContextEvent::Cache(rows);
    report(handlers, event).await
}
async fn report(handlers: Option<&std::path::Path>, event: ContextEvent) -> String {
    let file = handlers.map(|path| path.with_file_name(handoff::FILE));
    let path = file.as_deref();
    match handoff::prompt(path, event).await {
        Ok(text) => text,
        Err(error) => error.to_string(),
    }
}

async fn record(
    runtime: &mut Runtime,
    provider: &Provider,
    metrics: &mut Metrics,
    window: Window,
) -> Result<(), Error> {
    let policy = runtime::policy(runtime);
    match runtime::slot(policy, provider, window.minutes).await? {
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
        let reason = format!("{key}: {error}");
        Error::Quota(reason)
    })?;
    let Ok(number) = text.parse() else {
        let reason = format!("{key}: expected a number");
        let failure = Error::Quota(reason);
        return Err(failure);
    };
    let parsed = Some(number);
    Ok(parsed)
}

async fn update_window(
    runtime: &mut Runtime,
    provider: &Provider,
    metrics: &mut Metrics,
    headers: &reqwest::header::HeaderMap,
    [duration, percent, reset]: &[String; 3],
) -> Result<(), Error> {
    if let Some(minutes) = header(headers, duration)?
        && let Some(used_percent) = header(headers, percent)?
    {
        let mut window = Window {
            minutes,
            reset_at: None,
            used_percent,
        };
        match header(headers, reset) {
            Ok(timestamp) => window.reset_at = timestamp,
            Err(error) => tracing::warn!(%error),
        }
        record(runtime, provider, metrics, window).await?;
    }
    Ok(())
}

async fn reminder(
    input: &Conversation,
    handlers: Option<&std::path::Path>,
) -> Result<Option<serde_json::Value>, Error> {
    let directory = handlers.and_then(std::path::Path::parent);
    let message = crate::stop::reminder(directory, input.last_input_tokens).await?;
    let note = message.map(|content| serde_json::json!({"role":"developer","content":content}));
    Ok(note)
}

async fn request(
    link: &Link<'_>,
    turn: &Turn<'_>,
    runtime: &mut Runtime,
    input: &mut Conversation,
    guard: &mut Option<Guard>,
    notes: Notes<'_>,
) -> Result<(Source, Record), Error> {
    let provider = link.provider;
    let cwd = jobs::workspace(turn.registry);
    let directory = turn.handlers.and_then(std::path::Path::parent);
    let Notes {
        completion,
        reminder,
        started,
    } = notes;
    // Keep the prefix identical as ordinary turns and tool results are appended.
    let omitted = format!("{:?}", input.omitted);
    let instructions = runtime::instructions(runtime, omitted, &input.instructions.prompt).await?;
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
    let replay = runtime::replay(runtime, provider, working).await?;
    let attached = runtime::is_process(runtime, provider)? || runtime::is_acp(runtime, provider)?;
    let body = if attached {
        serde_json::json!({"model":provider.model})
    } else {
        let serialized = serde_json::to_string(&replay)?;
        let elapsed = started.elapsed();
        runtime::body(runtime, provider, &instructions, &serialized, key, elapsed).await?
    };
    let sent = time::SystemTime::now()
        .duration_since(time::UNIX_EPOCH)?
        .as_secs();
    let prompt = requests::Prompt {
        body: &body,
        cache_key: key,
        files: &input.instructions.digests,
        history: &replay,
        instructions: &instructions,
        sent,
        tools: runtime::definitions(runtime),
    };
    let previous = input.journal.requests.last();
    let record = requests::record(previous, provider, &prompt);
    if attached {
        let note = reminder.filter(|_| guard.is_none());
        let submission = agent::Prompt {
            completion,
            cwd,
            directory,
            instructions: &instructions,
            note,
        };
        agent::submit(runtime, provider, input, guard, submission).await?;
        return Ok((Source::Process, record));
    }
    let response = dispatch(runtime, link, key, &body).await?;
    input.attachment = None;
    let source = Source::Http(response);
    Ok((source, record))
}

async fn explain(
    runtime: &mut Runtime,
    provider: &Provider,
    reply: reqwest::Response,
    timeout: Option<time::Duration>,
) -> Result<ProviderReply, Error> {
    let status = reply.status().to_string();
    let bytes = silence::chunks::<Error>(reply, timeout)
        .try_concat()
        .await?;
    let body = match serde_json::from_slice(&bytes) {
        Ok(data) => data,
        Err(error) => {
            tracing::debug!(%error,"Non-JSON rejection");
            serde_json::Value::Null
        }
    };
    let timestamp = time::SystemTime::now()
        .duration_since(time::UNIX_EPOCH)?
        .as_secs();
    let now = i64::try_from(timestamp).map_err(|error| {
        tracing::error!(%error);
        runtime::Error::Action("timestamp")
    })?;
    let event = pank_gleam::contracts::provider::Event::Rejection { status, body, now };
    let adapter = runtime::policy(runtime);
    let rejection = runtime::request(adapter, provider, event).await?;
    Ok(rejection)
}

async fn rejected(
    runtime: &mut Runtime,
    provider: &Provider,
    reply: reqwest::Response,
    limit: Option<time::Duration>,
) -> Error {
    let status = reply.status();
    let headers = reply.headers();
    let retry_after = transport::retry_after(headers);
    match explain(runtime, provider, reply, limit).await {
        Ok(ProviderReply::Refused { message }) => Error::Refused { message },
        Ok(ProviderReply::Rejected { message, limit }) => {
            let limit = limit.map(|value| UsageLimit {
                resets_at: value.resets_at,
            });
            let rejection = Rejection { limit, message };
            Error::Rejected(rejection, status, retry_after)
        }
        Ok(_) => {
            let action = runtime::Error::Action("rejection");
            let error = Error::Runtime(action);
            let source = Box::new(error);
            Error::Unexplained { source, status }
        }
        Err(error) => {
            let source = Box::new(error);
            Error::Unexplained { source, status }
        }
    }
}

async fn dispatch(
    runtime: &mut Runtime,
    link: &Link<'_>,
    key: Option<&str>,
    body: &serde_json::Value,
) -> Result<reqwest::Response, Error> {
    let Link {
        client,
        local_port,
        provider,
        response_timeout,
        ..
    } = *link;
    let policy = runtime::policy(runtime);
    let settings = runtime::transport(policy, provider)?;
    let url = transport::address(&settings.endpoint, local_port)?;
    let request = |headers| {
        let target = url.clone();
        let builder = client
            .post(target)
            .headers(headers)
            .header("Accept", "text/event-stream")
            .json(body);
        let Some(session) = key else {
            return builder;
        };
        settings
            .session_headers
            .iter()
            .filter(|name| local_port.is_none() || transport::local_header(&settings, name))
            .fold(builder, |pending, name| pending.header(name, session))
    };
    let reply = transport::send(client, local_port, &settings, response_timeout, request).await?;
    if !reply.status().is_success() {
        let explanation = rejected(runtime, provider, reply, response_timeout);
        let failure = Box::pin(explanation).await;
        return Err(failure);
    }
    Ok(reply)
}

fn failed(provider: &Provider, reason: String, limit: Option<UsageLimit>) -> Error {
    let name = provider.name.clone();
    let rejection = Rejection {
        limit,
        message: reason,
    };
    Error::Failed(name, rejection)
}

fn diagnose(error: &Error, stage: Stage) -> Diagnosis {
    let failure = match error {
        Error::Transport(failure) => return transport::diagnose(failure),
        Error::Http(failure) => return transport::rejected(failure, Stage::Response),
        Error::Rejected(_, status, _) | Error::Unexplained { status, .. } => {
            let number = status.as_u16();
            return Diagnosis {
                failure: Failure::Http,
                stage: Stage::Response,
                status: Some(number),
            };
        }
        Error::Stream(eventsource_stream::EventStreamError::Transport(failure))
            if failure.is_timeout() =>
        {
            Failure::Timeout
        }
        Error::Silent(_) => Failure::Timeout,
        Error::Context(_) | Error::Agent(agent::Error::Process(process::Error::Missing(_))) => {
            Failure::Configuration
        }
        Error::Stream(_) | Error::Interrupted | Error::Agent(agent::Error::Process(_)) => {
            Failure::Streaming
        }
        Error::Agent(agent::Error::Rejected(_))
        | Error::Failed(..)
        | Error::StreamRejected { .. }
        | Error::Refused { .. } => Failure::Provider,
        Error::Runtime(_) | Error::Json(_) if stage == Stage::Send => {
            return Diagnosis {
                failure: Failure::Extension,
                stage: Stage::Prepare,
                status: None,
            };
        }
        Error::Runtime(runtime::Error::Json(_) | runtime::Error::StreamField { .. })
        | Error::Json(_) => Failure::Protocol,
        Error::Runtime(_) => Failure::Extension,
        Error::Agent(_)
        | Error::Archive(_)
        | Error::Plan(_)
        | Error::Cancelled
        | Error::Clock(_)
        | Error::Delegation(_)
        | Error::DelegationReply(_)
        | Error::Events(_)
        | Error::ExecutionShutdown(..)
        | Error::Handoff(_)
        | Error::Pause(_)
        | Error::Quota(_)
        | Error::Random(_)
        | Error::Receiver(_)
        | Error::Reminder(_)
        | Error::Reserve(_)
        | Error::Shutdown(_)
        | Error::Storage(_)
        | Error::Undelivered(_) => Failure::Internal,
    };
    Diagnosis {
        failure,
        stage,
        status: None,
    }
}

fn permanent(error: &Error) -> bool {
    if let Error::Unexplained { source, .. } = error {
        return !matches!(**source, Error::Http(_) | Error::Silent(_));
    }
    matches!(
        error,
        Error::Rejected(Rejection { limit: Some(_), .. }, ..)
            | Error::Stream(
                eventsource_stream::EventStreamError::Utf8(_)
                    | eventsource_stream::EventStreamError::Parser(_)
            )
    )
}

fn temporary(status: u16) -> bool {
    matches!(status, 408 | 429 | 500..=599)
}

fn transient(error: &Error) -> Option<Diagnosis> {
    let diagnosis = diagnose(error, Stage::Stream);
    let recoverable = match diagnosis.failure {
        Failure::Connection | Failure::Dns | Failure::Streaming | Failure::Timeout => true,
        Failure::Http => diagnosis.status.is_some_and(temporary),
        Failure::Authentication
        | Failure::Configuration
        | Failure::Extension
        | Failure::Internal
        | Failure::Protocol
        | Failure::Provider
        | Failure::Tls => false,
    };
    (recoverable && !permanent(error)).then_some(diagnosis)
}

fn reset_time(error: &Error) -> Option<u64> {
    if let Error::Rejected(rejection, ..) | Error::Failed(_, rejection) = error {
        return rejection.limit.as_ref()?.resets_at;
    }
    None
}

const fn requested_delay(error: &Error) -> Option<u32> {
    if let Error::Rejected(_, _, retry_after) = error {
        return *retry_after;
    }
    None
}

async fn observe<T>(
    trace: &mut diagnostics::Request,
    stage: Stage,
    task: impl Future<Output = Result<T, Error>>,
) -> Result<T, Error> {
    let span = diagnostics::enter(trace, stage);
    task.instrument(span).await.map_err(|mut error| {
        let diagnosis = diagnose(&error, stage);
        let rejection = if let Error::Refused { message } = &mut error {
            Some((message, "prompt"))
        } else if let Error::StreamRejected { message, .. } = &mut error {
            Some((message, "stream"))
        } else {
            None
        };
        let category = rejection.map(|(message, category)| {
            *message = format!("{message} (request ID: {})", diagnostics::request_id(trace));
            category
        });
        diagnostics::fail(trace, diagnosis, category);
        error
    })
}

async fn speak(
    history: &mut Vec<serde_json::Value>,
    start: usize,
    delta: String,
    output: &mpsc::Sender<Update>,
) -> Result<(), Error> {
    if !delta.is_empty() {
        if history.len() == start {
            history.push(serde_json::json!({"role":"assistant","content":""}));
            output.send(Update::MessageStart).await?;
        }
        let Some(serde_json::Value::String(text)) =
            history.last_mut().and_then(|item| item.get_mut("content"))
        else {
            return Err(Error::Interrupted);
        };
        text.push_str(&delta);
        let update = Update::MessageUpdate(delta);
        output.send(update).await?;
    }
    Ok(())
}

async fn reasoning(
    output: &mpsc::Sender<Update>,
    current: &mut bool,
    active: bool,
) -> Result<(), Error> {
    if *current != active {
        let update = Update::Reasoning(active);
        output.send(update).await?;
        *current = active;
    }
    Ok(())
}

async fn separate(
    history: &[serde_json::Value],
    start: usize,
    output: &mpsc::Sender<Update>,
) -> Result<usize, Error> {
    let end = history.len();
    if end > start {
        output.send(Update::MessageEnd).await?;
    }
    Ok(end)
}

fn account(metrics: &mut Metrics, reported: Option<serde_json::Value>) {
    metrics.reported.clone_from(&reported);
    match reported.map(Usage::deserialize).transpose() {
        Ok(usage) => metrics.usage = usage,
        Err(error) => {
            tracing::warn!(%error,"Invalid optional usage");
            metrics.usage = None;
        }
    }
}

async fn follow(
    runtime: &mut Runtime,
    provider: &Provider,
    guard: Option<&Guard>,
    metrics: &mut Metrics,
    output: &mpsc::Sender<Update>,
    input: &mut Conversation,
) -> Result<Round, Error> {
    let mut start = input.history.len();
    let mut thinking = false;
    loop {
        let attachment = input.attachment.as_mut().ok_or(Error::Interrupted)?;
        let activity = agent::advance(runtime, provider, attachment, guard).await?;
        if !matches!(activity, Activity::Limits { .. } | Activity::Ignore) {
            let active = matches!(activity, Activity::Reasoning { active: true });
            reasoning(output, &mut thinking, active).await?;
        }
        match activity {
            Activity::Message => start = separate(&input.history, start, output).await?,
            Activity::Text { delta } => speak(&mut input.history, start, delta, output).await?,
            Activity::Limits { windows } => {
                for value in windows {
                    let window = Window::deserialize(value)?;
                    record(runtime, provider, metrics, window).await?;
                }
            }
            Activity::Calls {
                output: items,
                usage,
            } => {
                separate(&input.history, start, output).await?;
                account(metrics, usage);
                let session = None;
                return Ok(Round { items, session });
            }
            Activity::ToolStarted {
                arguments,
                call,
                name,
            } => {
                let update = Update::Started {
                    arguments,
                    call,
                    name,
                };
                output.send(update).await?;
            }
            Activity::ToolLabel { call, label } => {
                let update = Update::Tool { call, label };
                output.send(update).await?;
            }
            Activity::ToolFinished { call, output: text } => {
                let update = Update::Finished { call, output: text };
                output.send(update).await?;
            }
            Activity::ToolFailed { call, output: text } => {
                let update = Update::Failed { call, output: text };
                output.send(update).await?;
            }
            Activity::Finished {
                output: items,
                session: identity,
                usage,
            } => {
                separate(&input.history, start, output).await?;
                if let Some(attached) = input.attachment.as_mut() {
                    while let Some(call) = agent::drain_open_tool(attached) {
                        let update = Update::Finished {
                            call,
                            output: String::new(),
                        };
                        output.send(update).await?;
                    }
                }
                account(metrics, usage);
                let session = Some(identity);
                return Ok(Round { items, session });
            }
            Activity::Failed { limit, message, .. } => {
                if let Some(attached) = input.attachment.as_mut() {
                    while let Some(call) = agent::drain_open_tool(attached) {
                        let update = Update::Failed {
                            call,
                            output: String::new(),
                        };
                        output.send(update).await?;
                    }
                }
                let failure = failed(provider, message, limit);
                return Err(failure);
            }
            Activity::Reasoning { .. }
            | Activity::Ignore
            | Activity::Ready
            | Activity::Reply { .. }
            | Activity::Started => {}
        }
    }
}

fn broken(error: eventsource_stream::EventStreamError<Error>) -> Error {
    let failure = match error {
        eventsource_stream::EventStreamError::Transport(Error::Http(cause)) => {
            eventsource_stream::EventStreamError::Transport(cause)
        }
        eventsource_stream::EventStreamError::Transport(cause) => return cause,
        eventsource_stream::EventStreamError::Utf8(cause) => {
            eventsource_stream::EventStreamError::Utf8(cause)
        }
        eventsource_stream::EventStreamError::Parser(cause) => {
            eventsource_stream::EventStreamError::Parser(cause)
        }
    };
    Error::Stream(failure)
}

async fn receive(
    runtime: &mut Runtime,
    link: &Link<'_>,
    (source, guard): (Source, Option<&Guard>),
    metrics: &mut Metrics,
    input: &mut Conversation,
) -> Result<Round, Error> {
    let Link {
        output, provider, ..
    } = *link;
    match source {
        Source::Http(reply) => {
            let history = &mut input.history;
            let items = stream(runtime, link, reply, metrics, history).await?;
            let session = None;
            Ok(Round { items, session })
        }
        Source::Process => match follow(runtime, provider, guard, metrics, output, input).await {
            Err(error) => {
                input.attachment = None;
                Err(error)
            }
            round => round,
        },
    }
}

async fn normalize_items(
    runtime: &mut Runtime,
    provider: &Provider,
    output: &[serde_json::Value],
) -> Result<Vec<serde_json::Value>, Error> {
    let count = output.len();
    let mut items = Vec::with_capacity(count);
    for item in output {
        let adapter = runtime::policy(runtime);
        let normalized = runtime::normalize(adapter, provider, item).await?;
        items.push(normalized);
    }
    Ok(items)
}

async fn stream(
    runtime: &mut Runtime,
    link: &Link<'_>,
    reply: reqwest::Response,
    metrics: &mut Metrics,
    history: &mut Vec<serde_json::Value>,
) -> Result<Vec<serde_json::Value>, Error> {
    let Link {
        output,
        provider,
        response_timeout,
        ..
    } = *link;
    let round_start = history.len();
    let mut start = round_start;
    let headers = reply.headers();
    let definition = runtime::policy(runtime);
    let quota = runtime::quota(definition, provider)?;
    for group in &quota.headers {
        if let Err(error) = update_window(runtime, provider, metrics, headers, group).await {
            tracing::warn!(%error);
        }
    }
    let capture = std::env::var_os("PANK_CAPTURE_RESPONSE").map(|name| {
        (
            std::path::PathBuf::from(name),
            crate::fixture::quota(headers, &quota.headers),
        )
    });
    let mut windows = None;
    let chunks = silence::chunks(reply, response_timeout).eventsource();
    let mut events = std::pin::pin!(chunks);
    let mut thinking = false;
    loop {
        let event = events
            .next()
            .await
            .ok_or(Error::Interrupted)?
            .map_err(broken)?;
        let policy = runtime::policy(runtime);
        let event = runtime::event(policy, provider, &event.data).await?;
        if !matches!(event, Event::Limits { .. } | Event::Metadata) {
            let active = matches!(event, Event::Reasoning(true));
            reasoning(output, &mut thinking, active).await?;
        }
        match event {
            Event::Delta { delta } => {
                speak(history, start, delta, output).await?;
            }
            Event::Message => start = separate(history, start, output).await?,
            Event::Completed { response } => {
                separate(history, start, output).await?;
                if let Some((path, observed)) = capture {
                    let counts = response.usage.as_ref();
                    if let Err(error) = crate::fixture::save(&path, observed, windows, counts).await
                    {
                        tracing::warn!(%error,"Cannot save response fixture");
                    }
                }
                account(metrics, response.usage);
                break normalize_items(runtime, provider, &response.output).await;
            }
            Event::Limits { rate_limits } => {
                if capture.is_some() {
                    let sanitized = crate::fixture::limits(&rate_limits, &quota.paths);
                    windows = Some(sanitized);
                }
                for path in &quota.paths {
                    if let Some(value) = rate_limits.pointer(path)
                        && let Ok(window) = Window::deserialize(value)
                    {
                        record(runtime, provider, metrics, window).await?;
                    }
                }
            }
            Event::Refused { message } => break Err(Error::Refused { message }),
            Event::Failure { message } => {
                let provider = provider.name.clone();
                break Err(Error::StreamRejected { provider, message });
            }
            Event::Failed { response } => {
                discard(history, round_start, output).await?;
                let provider = provider.name.clone();
                let message = response.to_string();
                break Err(Error::StreamRejected { provider, message });
            }
            Event::Reasoning(_) | Event::Metadata => {}
        }
    }
}

// Usage is queried on demand instead of mutating the cacheable instructions.
pub async fn usage_report(
    input: &Conversation,
    metrics: &Metrics,
    window: std::num::NonZeroU32,
    minimum: u32,
    handlers: Option<&std::path::Path>,
) -> String {
    let summary = context::report(input);
    usage_snapshot(summary, metrics, window, minimum, handlers).await
}

async fn usage_snapshot(
    summary: String,
    metrics: &Metrics,
    window: std::num::NonZeroU32,
    minimum: u32,
    handlers: Option<&std::path::Path>,
) -> String {
    let input = metrics.usage.as_ref().and_then(requests::input);
    let requests = requests::view(&metrics.cache, 0);
    report(
        handlers,
        ContextEvent::Usage {
            summary,
            minimum,
            input,
            window,
            requests,
        },
    )
    .await
}

fn outcome(content: String, success: bool) -> Outcome {
    let status = if success {
        Status::Success
    } else {
        Status::Error
    };
    Outcome {
        images: Vec::new(),
        content,
        details: None,
        diff: Vec::new(),
        status,
        entries: Vec::new(),
    }
}

fn tool_update(call: String, result: &mut Outcome) -> Update {
    let output = match &result.details {
        Some(detail) => detail.clone(),
        None => result.content.clone(),
    };
    match result.status {
        Status::Success if !result.diff.is_empty() => Update::Edited {
            call,
            output,
            lines: std::mem::take(&mut result.diff),
        },
        Status::Success => Update::Finished { call, output },
        Status::Error | Status::Cancelled => Update::Failed { call, output },
    }
}

async fn extension_tool(
    emitter: &Emitter,
    registration: events::Registration,
    call: &Invocation,
) -> Outcome {
    let name = call.name.clone();
    let arguments = call.arguments.clone();
    match events::invoke(emitter, registration, name, arguments).await {
        Ok(text) => outcome(text, true),
        Err(reason) => outcome(format!("Tool failed: {reason}"), false),
    }
}

fn nested_output(result: Outcome) -> Result<javascript::Output, String> {
    match result.status {
        Status::Success => {
            let output = match result.images.into_iter().next() {
                Some(image) => javascript::Output::Json(serde_json::json!(image)),
                None => javascript::Output::Text(result.content),
            };
            Ok(output)
        }
        Status::Cancelled | Status::Error => Err(result.content),
    }
}

async fn nested(
    dispatch: &Dispatch<'_>,
    parent: &str,
    method: javascript::Tool,
    arguments: String,
) -> Result<javascript::Output, String> {
    let call = Invocation {
        name: method.name,
        arguments,
        call_id: parent.to_owned(),
    };
    let turn = dispatch.turn;
    let registry = turn.registry;
    let action = {
        let session = dispatch.session.lock().await;
        let available =
            runtime::nested_tools(session.runtime).any(|(name, _, _)| name == call.name);
        if !available {
            let reason = "Tool no longer available".to_owned();
            return Err(reason);
        }
        runtime::capability(session.runtime, &call.name).copied()
    };
    let checked = authorize(turn, &call, action).await?;
    let mut session = dispatch.session.lock().await;
    let Session { input, runtime } = &mut *session;
    let replacement = override_tool(turn, runtime, &call, input)
        .await
        .map_err(|error| error.to_string())?;
    if let Some(result) = replacement {
        return nested_output(result);
    }
    let result = match action {
        Some(Capability::Jobs) => {
            let args = call.arguments.clone();
            let request = job_request(runtime, registry, args)
                .await
                .map_err(|error| error.to_string())?;
            job_outcome(
                Session { input, runtime },
                turn,
                dispatch.metrics,
                &call,
                &request,
            )
            .await
        }
        Some(Capability::Sessions(query)) => {
            let location = input.journal.target.as_ref();
            transcript_tool(query, location, turn.handlers, &call.arguments).await
        }
        Some(Capability::Usage) => {
            let report = usage_report(
                input,
                dispatch.metrics,
                turn.context,
                turn.refresh_min_tokens,
                turn.handlers,
            )
            .await;
            outcome(report, true)
        }
        Some(Capability::Search(kind)) => {
            drop(session);
            let file = turn.handlers.map(|path| path.with_file_name("agent.gleam"));
            let path = file.as_deref();
            return jobs::search(registry, path, checked, kind)
                .await
                .map(javascript::Output::Json)
                .map_err(|error| error.to_string());
        }
        Some(Capability::Shell) => {
            drop(session);
            let file = turn.handlers.map(|path| path.with_file_name("agent.gleam"));
            let path = file.as_deref();
            return jobs::shell_result(registry, path, checked)
                .await
                .map(javascript::Output::Json)
                .map_err(|error| error.to_string());
        }
        _ => {
            let strategy = runtime::strategy(session.runtime);
            drop(session);
            let observer = dispatch.observer.as_ref();
            native_tool(
                checked,
                registry,
                turn.handlers,
                action,
                &call,
                observer,
                strategy,
            )
            .await
        }
    };
    nested_output(result)
}

async fn codemode(
    checked: crate::lifecycle::Checked<'_>,
    turn: &Turn<'_>,
    runtime: &mut Runtime,
    call: &Invocation,
    input: &mut Conversation,
    metrics: &Metrics,
    output: &mpsc::Sender<Update>,
) -> Result<Result<crate::images::Report, tools::Error>, Error> {
    let registry = turn.registry;
    let (progress, mut steps) = mpsc::unbounded_channel();
    let emitter = jobs::emitter(registry);
    let strategy = runtime::strategy(runtime);
    let enabled = runtime::script_tools(runtime);
    let recorder = input.experiment.clone();
    let scripts = input.scripts.clone();
    let store = input.javascript.clone();
    let state = Session { input, runtime };
    let work = async move {
        let session = tokio::sync::Mutex::new(state);
        let dispatch = Dispatch {
            metrics,
            observer: recorder,
            session,
            turn,
        };
        let invoke = |method, arguments| nested(&dispatch, &call.call_id, method, arguments);
        let access = javascript::Access {
            enabled,
            invoke,
            scripts: Some(scripts),
            store,
        };
        let observer = dispatch.observer.as_ref();
        let jobs = Some(registry);
        tools::code_checked(
            checked,
            &progress,
            observer,
            &call.call_id,
            jobs,
            access,
            strategy,
        )
        .await
    };
    let report = async {
        let mut operations = Operations::new();
        while let Some((index, operation)) = steps.recv().await {
            let change = Change {
                call: call.call_id.clone(),
                index,
                operation: operation.clone(),
            };
            events::progress(emitter, &call.name, &change);
            let update = Update::Progress(change);
            output.send(update).await?;
            operations.insert(index, operation);
        }
        Ok::<_, Error>(operations)
    };
    let (result, reported) = tokio::join!(work, report);
    let calls = Calls::from([(call.call_id.clone(), reported?)]);
    crate::sessions::record_operations(input, &calls)?;
    Ok(result)
}

async fn transcript_tool(
    query: tools::Query,
    target: Option<&crate::journal::Target>,
    handlers: Option<&std::path::Path>,
    arguments: &str,
) -> Outcome {
    let file = handlers.map(|path| path.with_file_name(handoff::FILE));
    let path = file.as_deref();
    match archive::execute(query, target, path, arguments).await {
        Ok(text) => outcome(text, true),
        Err(error) => outcome(format!("Tool failed: {error}"), false),
    }
}

async fn refresh_tool(
    checked: &crate::lifecycle::Checked<'_>,
    input: &mut Conversation,
    turn: &Turn<'_>,
) -> Outcome {
    let arguments = crate::lifecycle::arguments(checked);
    if !matches!(serde_json::from_str(arguments), Ok(serde_json::Value::Object(fields)) if fields.is_empty())
    {
        let reason = "context_refresh takes no arguments".to_owned();
        return outcome(reason, false);
    }
    let file = turn.handlers.map(|path| path.with_file_name(handoff::FILE));
    let event = ContextEvent::Refresh {
        input: input.last_input_tokens,
        minimum: turn.refresh_min_tokens,
    };
    let path = file.as_deref();
    match handoff::optional(path, event).await {
        Ok(None) => (),
        Ok(Some(reason)) => return outcome(reason, false),
        Err(error) => {
            let reason = error.to_string();
            return outcome(reason, false);
        }
    }
    if input.compact.is_some() {
        let message = "Context refresh already requested".to_owned();
        let result = outcome(message, false);
        return result;
    }
    let compact = context::Compact::Agent;
    input.compact = Some(compact);
    let message = "Context refresh scheduled".to_owned();
    outcome(message, true)
}

fn job_scope(runtime: &Runtime, registry: &jobs::Registry, call: &Invocation) -> jobs::Registry {
    let enabled = runtime::nested_tools(runtime)
        .filter(|(name, action, _)| {
            if *name == "background_input" {
                return matches!(action, Capability::Jobs);
            }
            !matches!(action, Capability::Jobs)
                && (*name != "bash" || matches!(action, Capability::Shell))
        })
        .map(|(name, action, _)| {
            let capability = Some(action);
            let hook = hook_name(name, capability);
            (name.to_owned(), hook.to_owned())
        })
        .collect();
    jobs::invocation(registry, &call.call_id, &call.name, enabled)
}

async fn job_request(
    runtime: &mut Runtime,
    registry: &jobs::Registry,
    arguments: String,
) -> Result<String, Error> {
    let running = jobs::running(registry).await;
    let request = runtime::job_request(runtime, &arguments, running).await?;
    Ok(request)
}

fn debug_errors(registry: &jobs::Registry, raw: &str) -> Outcome {
    if !matches!(serde_json::from_str(raw), Ok(serde_json::Value::Object(fields)) if fields.is_empty())
    {
        let reason = "debug_errors takes no arguments".to_owned();
        return outcome(reason, false);
    }
    let emitter = jobs::emitter(registry);
    let view = events::listener_view(emitter);
    if let Some(report) = crate::listeners::registry::diagnostics(&view) {
        outcome(report, true)
    } else {
        let reason = "No terminal diagnostics available for this session".to_owned();
        outcome(reason, false)
    }
}

async fn control_ui(arguments: &str, input: &Conversation, turn: &Turn<'_>) -> Outcome {
    if matches!(turn.agent, Agent::Delegated(_)) {
        let reason = "ui_control requires the main terminal".to_owned();
        return outcome(reason, false);
    }
    match crate::ui_control::request(arguments, input, turn.registry, turn.handlers).await {
        Ok(state) => outcome(state, true),
        Err(reason) => outcome(reason, false),
    }
}

fn debug_ui(registry: &jobs::Registry, raw: &str) -> Outcome {
    use crate::listeners::debug;
    let emitter = jobs::emitter(registry);
    let view = events::listener_view(emitter);
    match crate::listeners::registry::tool(&view, raw) {
        Ok(debug::Feedback::Listed(names)) => outcome(names, true),
        Ok(debug::Feedback::Changed) => {
            let message = "Preview updated".into();
            outcome(message, true)
        }
        Err(reason) => outcome(reason, false),
    }
}

async fn native_tool(
    checked: crate::lifecycle::Checked<'_>,
    registry: &jobs::Registry,
    handlers: Option<&std::path::Path>,
    action: Option<Capability>,
    call: &Invocation,
    observer: Option<&crate::experiment::Recorder>,
    strategy: crate::edit::Strategy,
) -> Outcome {
    let result = match action {
        Some(Capability::Read) => {
            let jobs = Some(registry);
            return match tools::read_checked(checked, observer, &call.call_id, jobs, strategy).await
            {
                Ok(crate::images::Input::Image(image)) => {
                    let text = String::new();
                    image_outcome(text, vec![image])
                }
                Ok(crate::images::Input::Text(text)) => outcome(text, true),
                Err(error) => tool_failure(&error),
            };
        }
        Some(Capability::Edit(operation)) => {
            return match tools::edit_checked(checked, operation, registry, handlers).await {
                Ok(edit) => Outcome {
                    diff: edit.lines,
                    ..outcome(edit.summary, true)
                },
                Err(error) => tool_failure(&error),
            };
        }
        Some(Capability::Write) => tools::write_checked(checked).await,
        Some(Capability::Search(kind)) => {
            let file = handlers.map(|path| path.with_file_name("agent.gleam"));
            let path = file.as_deref();
            jobs::search(registry, path, checked, kind)
                .await
                .map(|value| value.to_string())
                .map_err(tools::Error::Job)
        }
        Some(Capability::Shell) => {
            let file = handlers.map(|path| path.with_file_name("agent.gleam"));
            let path = file.as_deref();
            match jobs::run_checked(registry, path, checked).await {
                Ok((text, success)) => {
                    let finished = outcome(text, success);
                    return finished;
                }
                Err(error) => {
                    let failure = tools::Error::Job(error);
                    Err(failure)
                }
            }
        }
        Some(Capability::DebugErrors) => return debug_errors(registry, &call.arguments),
        Some(Capability::DebugUi) => return debug_ui(registry, &call.arguments),
        Some(Capability::Extension(registration)) => {
            let emitter = jobs::emitter(registry);
            let finished = extension_tool(emitter, registration, call).await;
            return finished;
        }
        _ => Err(tools::Error::Registry),
    };
    tool_outcome(result)
}

fn image_outcome(text: String, images: Vec<crate::images::Image>) -> Outcome {
    let mut result = outcome(text, true);
    if !images.is_empty() {
        let details = crate::images::details(&result.content, &images);
        result.details = Some(details);
        result.images = images;
    }
    result
}

fn tool_outcome(result: Result<String, tools::Error>) -> Outcome {
    match result {
        Ok(text) => outcome(text, true),
        Err(error) => tool_failure(&error),
    }
}

fn tool_failure(error: &tools::Error) -> Outcome {
    let mut failure = outcome(format!("Tool failed: {error}"), false);
    if matches!(error, tools::Error::Shell(shell::Error::Cancelled)) {
        failure.status = Status::Cancelled;
    }
    failure
}

async fn plan_facts(runtime: &Runtime, turn: &Turn<'_>) -> serde_json::Value {
    match current_plan(runtime, turn).await {
        Ok(Some(plan)) => match crate::phase::progress(&plan) {
            Ok(facts) => facts,
            Err(error) => {
                tracing::warn!(%error, "Invalid plan");
                serde_json::Value::Null
            }
        },
        Ok(None) => serde_json::Value::Null,
        Err(error) => {
            tracing::warn!(%error, "Plan unavailable");
            serde_json::Value::Null
        }
    }
}

async fn review_plans(
    runtime: &Runtime,
    turn: &Turn<'_>,
    input: &mut Conversation,
) -> Result<(), Error> {
    use pank_gleam::contracts::listener::Event;
    for (key, endpoint) in runtime::reviews(runtime) {
        if !matches!(turn.agent, Agent::Main(_)) || turn.origin == events::TurnOrigin::Compact {
            break;
        }
        let Some(saved) = crate::sessions::latest(input, key) else {
            continue;
        };
        let plan = plan_facts(runtime, turn).await;
        let event = Event::PlanFinished { saved, plan };
        let result = invoke_listener(endpoint, event, input).await?;
        if !matches!(result.status, Status::Success) {
            tracing::warn!(reason=%result.content, "Plan review failed");
        }
    }
    Ok(())
}

async fn override_tool(
    turn: &Turn<'_>,
    runtime: &mut Runtime,
    call: &Invocation,
    input: &mut Conversation,
) -> Result<Option<Outcome>, Error> {
    use pank_gleam::contracts::listener::Event;
    if let Some(mut route) = runtime::route(runtime, &call.name, &call.arguments) {
        let request = match runtime::delegation_request(&mut route).await {
            Ok(request) => request,
            Err(error) => {
                let message = format!("Tool failed: {error}");
                let invalid = outcome(message, false);
                let rejected = Some(invalid);
                return Ok(rejected);
            }
        };
        let (reply, response) = tokio::sync::oneshot::channel();
        let action = runtime::Action::Tool { request, reply };
        runtime::send(&mut route, action).await?;
        let result = match response.await? {
            Ok(text) => {
                let result = runtime::delegation_result(route, text).await?;
                outcome(result, true)
            }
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
    let Some(endpoint) = runtime::listener(runtime, &call.name) else {
        return Ok(None);
    };
    let name = call.name.clone();
    let arguments = call.arguments.clone();
    let event = if let Some(key) = crate::listeners::registry::review_key(endpoint) {
        let saved = crate::sessions::latest(input, key).into();
        let facts = plan_facts(runtime, turn);
        let plan = Box::pin(facts).await;
        Event::PlanRequest {
            name,
            arguments,
            saved,
            plan,
        }
    } else {
        let entries = crate::sessions::namespaces(input)?;
        Event::Invoke {
            call: call.call_id.clone(),
            name,
            arguments,
            entries,
        }
    };
    let result = invoke_listener(endpoint, event, input).await?;
    let reply = Some(result);
    Ok(reply)
}

async fn invoke_listener(
    endpoint: &crate::listeners::registry::Endpoint,
    event: pank_gleam::contracts::listener::Event,
    input: &mut Conversation,
) -> Result<Outcome, Error> {
    let mut result: Outcome = match crate::listeners::registry::invoke(endpoint, event).await {
        Ok(value) => serde_json::from_value(value)?,
        Err(reason) => outcome(reason, false),
    };
    for entry in result.entries.drain(..) {
        crate::sessions::extension(input, &entry.namespace, &entry.data)?;
    }
    Ok(result)
}
fn job_text(result: Outcome) -> Result<String, String> {
    match result.status {
        Status::Success if !result.images.is_empty() => {
            let reason =
                "Background jobs cannot return images. Use read or codemode directly.".to_owned();
            Err(reason)
        }
        Status::Success => Ok(result.content),
        Status::Cancelled | Status::Error => Err(result.content),
    }
}

async fn prepare_job(
    session: &mut Session<'_>,
    turn: &Turn<'_>,
    metrics: &Metrics,
    call: Invocation,
    approval: crate::lifecycle::Approved,
) -> Result<Option<jobs::Task>, String> {
    let action = runtime::capability(session.runtime, &call.name).copied();
    let replacement = override_tool(turn, session.runtime, &call, session.input)
        .await
        .map_err(|error| error.to_string())?;
    if let Some(result) = replacement {
        let task: jobs::Task = Box::pin(async move { job_text(result) });
        let prepared = Some(task);
        return Ok(prepared);
    }
    let file = turn.handlers.map(std::path::Path::to_owned);
    let task: jobs::Task = match action {
        Some(Capability::Shell) => return Ok(None),
        Some(Capability::Sessions(query)) => {
            let target = session.input.journal.target.clone();
            Box::pin(async move {
                let location = target.as_ref();
                let handlers = file.as_deref();
                let result = transcript_tool(query, location, handlers, &call.arguments).await;
                job_text(result)
            })
        }
        Some(Capability::Usage) => {
            let summary = context::report(session.input);
            let snapshot = metrics.clone();
            let window = turn.context;
            let minimum = turn.refresh_min_tokens;
            Box::pin(async move {
                let handlers = file.as_deref();
                let text = usage_snapshot(summary, &snapshot, window, minimum, handlers).await;
                Ok(text)
            })
        }
        _ => {
            let registry = std::sync::Arc::clone(turn.registry);
            let strategy = runtime::strategy(session.runtime);
            let observer = session.input.experiment.clone();
            Box::pin(async move {
                let checked = crate::lifecycle::checked(&approval);
                let handlers = file.as_deref();
                let recorder = observer.as_ref();
                let result = native_tool(
                    checked, &registry, handlers, action, &call, recorder, strategy,
                )
                .await;
                job_text(result)
            })
        }
    };
    let prepared = Some(task);
    Ok(prepared)
}

async fn job_outcome(
    session: Session<'_>,
    turn: &Turn<'_>,
    metrics: &Metrics,
    parent: &Invocation,
    request: &str,
) -> Outcome {
    let registry = job_scope(session.runtime, turn.registry, parent);
    let state = tokio::sync::Mutex::new(session);
    let prepare = |name, approval| {
        let shared = &state;
        async move {
            let mut active = shared.lock().await;
            let checked = crate::lifecycle::checked(&approval);
            let arguments = crate::lifecycle::arguments(&checked).to_owned();
            let call = Invocation {
                name,
                arguments,
                call_id: parent.call_id.clone(),
            };
            prepare_job(&mut active, turn, metrics, call, approval).await
        }
    };
    let file = turn.handlers.map(|root| root.with_file_name("agent.gleam"));
    let policy = file.as_deref();
    match jobs::workflow(&registry, policy, &parent.name, request, prepare).await {
        Ok(text) => outcome(text, true),
        Err(error) => {
            let text = error.to_string();
            outcome(text, false)
        }
    }
}

fn hook_name(name: &str, action: Option<Capability>) -> &str {
    match action {
        Some(Capability::Edit(_)) => "edit",
        Some(Capability::Write) => "write",
        Some(Capability::Search(kind)) => crate::search::name(kind),
        Some(Capability::Shell) => "bash",
        Some(Capability::Read) => "read",
        Some(Capability::Codemode) => "codemode",
        _ => name,
    }
}

async fn authorize<'call>(
    turn: &'call Turn<'_>,
    call: &'call Invocation,
    action: Option<Capability>,
) -> Result<crate::lifecycle::Checked<'call>, String> {
    let name = hook_name(&call.name, action);
    let call_id = call.call_id.as_str();
    let id = Some(call_id);
    let tool = crate::lifecycle::Tool {
        identity: jobs::identity(turn.registry, id),
        arguments: &call.arguments,
        cwd: jobs::workspace(turn.registry),
        name,
    };
    let capability = action.as_ref();
    let paths = tools::reads(capability, &call.arguments)
        .map_err(|error| format!("Tool failed: {error}"))?;
    let reserve = jobs::reserve(turn.registry);
    crate::lifecycle::check(reserve, turn.handlers, tool, &paths).await
}

async fn run(
    runtime: &mut Runtime,
    call: Invocation,
    turn: &Turn<'_>,
    metrics: &Metrics,
    input: &mut Conversation,
    output: &mpsc::Sender<Update>,
) -> Result<(serde_json::Value, Outcome), Error> {
    let handlers = turn.handlers;
    let registry = turn.registry;
    let id = call.call_id.clone();
    let labelled = |label: String| Update::Tool {
        call: id.clone(),
        label,
    };
    let started = Update::Started {
        arguments: call.arguments.clone(),
        call: id.clone(),
        name: call.name.clone(),
    };
    output.send(started).await?;
    let action = runtime::capability(runtime, &call.name).copied();
    let approval = authorize(turn, &call, action);
    let checked = match Box::pin(approval).await {
        Ok(approved) => approved,
        Err(reason) => {
            let label = labelled(format!("{}: on_tool", call.name));
            output.send(label).await?;
            let denied = outcome(reason, false);
            return finish_tool(runtime, call.call_id, denied, output).await;
        }
    };
    let replacement = override_tool(turn, runtime, &call, input).await?;
    let result = if let Some(text) = replacement {
        let event = labelled(format!("{}: tools.gleam", call.name));
        output.send(event).await?;
        text
    } else if matches!(action, Some(Capability::Jobs)) {
        let args = call.arguments.clone();
        let request = job_request(runtime, registry, args).await?;
        let name = call.name.clone();
        let event = labelled(name);
        output.send(event).await?;
        job_outcome(Session { input, runtime }, turn, metrics, &call, &request).await
    } else {
        let name = call.name.clone();
        let label = labelled(name);
        output.send(label).await?;
        match action {
            Some(Capability::Usage) => {
                let report = usage_report(
                    input,
                    metrics,
                    turn.context,
                    turn.refresh_min_tokens,
                    handlers,
                )
                .await;
                outcome(report, true)
            }
            Some(Capability::UiControl) => {
                let request = control_ui(&call.arguments, input, turn);
                Box::pin(request).await
            }
            Some(Capability::Compact) => refresh_tool(&checked, input, turn).await,
            Some(Capability::Codemode) => {
                let work = codemode(checked, turn, runtime, &call, input, metrics, output);
                match Box::pin(work).await? {
                    Ok(report) => image_outcome(report.text, report.images),
                    Err(error) => tool_failure(&error),
                }
            }
            Some(Capability::Sessions(query)) => {
                let location = input.journal.target.as_ref();
                let work = transcript_tool(query, location, handlers, &call.arguments);
                Box::pin(work).await
            }
            _ => {
                let observer = input.experiment.as_ref();
                let strategy = runtime::strategy(runtime);
                let work = native_tool(
                    checked, registry, handlers, action, &call, observer, strategy,
                );
                Box::pin(work).await
            }
        }
    };
    finish_tool(runtime, call.call_id, result, output).await
}

async fn finish_tool(
    runtime: &mut Runtime,
    id: String,
    mut result: Outcome,
    output: &mpsc::Sender<Update>,
) -> Result<(serde_json::Value, Outcome), Error> {
    let identity = id.clone();
    let finished = tool_update(identity, &mut result);
    output.send(finished).await?;
    let event = pank_gleam::contracts::provider::Event::ToolOutput {
        id: id.clone(),
        content: crate::images::content(&result.content, &result.images),
    };
    let adapter = runtime::policy(runtime);
    let item = runtime::record(adapter, event).await?;
    Ok((item, result))
}

#[tracing::instrument(skip_all)]
pub async fn send(
    context: std::num::NonZeroU32,
    client: &reqwest::Client,
    local_port: Option<u16>,
    provider: &Provider,
    input: &mut Conversation,
    output: &mpsc::Sender<Update>,
) -> Result<Metrics, Error> {
    let registry = jobs::Registry::default();
    let steering = Steering::default();
    let turn = Turn {
        context,
        refresh_min_tokens: tools::REFRESH_MIN_TOKENS,
        agent: Agent::Main(None),
        handlers: None,
        origin: events::TurnOrigin::User,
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

async fn assemble(
    directory: Option<&std::path::Path>,
    emitter: &Emitter,
    turn: &Turn<'_>,
    provider: &Provider,
    strategy: crate::edit::Strategy,
) -> Result<Assembled, Error> {
    let restriction = handoff::restriction(directory, provider, false).await?;
    let mut runtime =
        runtime::runtime(provider, directory, strategy, turn.refresh_min_tokens).await?;
    let (names, options) = match &turn.agent {
        Agent::Standalone(names) => (Some(*names), crate::config::options()),
        Agent::Delegated(names) => (Some(*names), &crate::config::Options::default()),
        Agent::Main(channel) => {
            if let Some(delegation) = channel {
                let connection = delegation.clone();
                runtime::delegate(&mut runtime, connection).await?;
            }
            (None, crate::config::options())
        }
    };
    let reserved = runtime::reserved(&runtime);
    let names_taken = reserved.clone();
    let extensions = events::tools(emitter, names_taken).await?;
    let mut diagnostics = runtime::diagnostics(&mut runtime);
    let candidate = extensions.clone();
    match runtime::extend(&mut runtime, candidate) {
        Ok(()) => events::publish(emitter, extensions, reserved),
        Err(error) => {
            let reason = error.to_string();
            diagnostics.push(reason);
            let previous = events::accepted(emitter);
            runtime::extend(&mut runtime, previous)?;
        }
    }
    if let Some(bus) = events::bus(emitter) {
        for reason in diagnostics {
            let message = events::Notice::Feedback(reason);
            events::notify(&bus, message);
        }
    }
    let fresh = restriction.is_none();
    runtime::select_tools(&mut runtime, names, fresh, options).await?;
    let assembled = Assembled {
        restriction,
        runtime,
    };
    Ok(assembled)
}

async fn subagents(runtime: &Runtime, turn: &Turn<'_>) -> Result<serde_json::Value, Error> {
    let Some(sender) = runtime::delegates(runtime) else {
        let none = serde_json::json!([]);
        return Ok(none);
    };
    if let Err(reason) = permitted(turn, "subagents_list", "{}").await {
        tracing::debug!(%reason, "Subagent list unavailable");
        let none = serde_json::json!([]);
        return Ok(none);
    }
    let (reply, response) = tokio::sync::oneshot::channel();
    let action = runtime::Action::Roster { reply };
    sender.send(action).await?;
    let rows = serde_json::Value::Array(response.await?);
    Ok(rows)
}

async fn hand_off(
    active: &Assembled,
    directory: Option<&std::path::Path>,
    input: &mut Conversation,
    answered: usize,
    turn: &Turn<'_>,
    output: &mpsc::Sender<Update>,
) -> Result<bool, Error> {
    let request = input.compact.take();
    if matches!(request, Some(context::Compact::Reopened))
        && !handoff::due(directory, ContextEvent::Reopened).await?
    {
        return Ok(false);
    }
    let answered = if matches!(
        request,
        Some(context::Compact::Expired | context::Compact::Reopened)
    ) {
        input
            .history
            .iter()
            .rposition(context::user)
            .filter(|index| *index >= answered)
            .ok_or(Error::Interrupted)?
    } else {
        answered
    };
    if request.is_none() {
        let Some(tokens) = input.last_input_tokens else {
            return Ok(false);
        };
        let unanswered = input.history.get(answered..).ok_or(Error::Interrupted)?;
        let added = handoff::size(unanswered);
        if !handoff::due(
            directory,
            ContextEvent::Limit {
                input: tokens,
                added,
                window: turn.context,
            },
        )
        .await?
        {
            return Ok(false);
        }
    }
    let (trigger, projection) = match request {
        Some(context::Compact::Manual) => (events::Trigger::Manual, Projection::Transcript),
        Some(context::Compact::Agent) => {
            let projection = if matches!(turn.agent, Agent::Main(_))
                && input.journal.target.is_some()
                && runtime::transcript_reader(&active.runtime).is_some()
            {
                Projection::Latest(None)
            } else {
                Projection::Transcript
            };
            (events::Trigger::Agent, projection)
        }
        Some(context::Compact::Reference(id)) => {
            if !matches!(turn.agent, Agent::Main(_)) {
                let reason = "This role cannot reference other sessions".to_owned();
                let error = Error::Context(reason);
                return Err(error);
            }
            let reference = Some(id);
            (events::Trigger::Handoff, Projection::Latest(reference))
        }
        requested @ (None
        | Some(
            context::Compact::Handoff | context::Compact::Expired | context::Compact::Reopened,
        )) => {
            let trigger = if requested.is_none() {
                events::Trigger::Budget
            } else {
                events::Trigger::Handoff
            };
            if matches!(turn.agent, Agent::Main(_)) {
                (trigger, Projection::Latest(None))
            } else if let Some(selected) = role_projection(directory, turn, &active.runtime).await?
            {
                (trigger, Projection::Role(selected))
            } else if matches!(trigger, events::Trigger::Budget) {
                return Ok(false);
            } else {
                let reason = "This role does not support handoff".to_owned();
                let error = Error::Context(reason);
                return Err(error);
            }
        }
    };
    let emitter = jobs::emitter(turn.registry);
    let tokens = input.last_input_tokens;
    let attempt = compact(active, directory, input, answered, turn, projection);
    let pending = Box::pin(attempt);
    events::compaction(emitter, trigger, tokens, pending).await?;
    if let Some(notice) = handoff::notice(directory, trigger, tokens).await? {
        let update = Update::Notice(notice);
        output.send(update).await?;
    }
    Ok(true)
}

async fn role_projection(
    directory: Option<&std::path::Path>,
    turn: &Turn<'_>,
    runtime: &Runtime,
) -> Result<Option<handoff::Projection>, Error> {
    let emitter = jobs::emitter(turn.registry);
    let event = ContextEvent::RoleResume {
        role: events::agent(emitter).to_owned(),
        id: events::session(emitter).to_owned(),
        jobs: running_jobs(runtime, turn).await,
    };
    let source = directory.map(|path| path.join(handoff::FILE));
    let path = source.as_deref();
    let selected = handoff::selection(path, event).await?;
    if selected
        .as_ref()
        .is_some_and(|value| !value.roles.contains("user"))
    {
        let reason = "Worker handoff must retain the assignment and steering".to_owned();
        let error = Error::Context(reason);
        return Err(error);
    }
    Ok(selected)
}

async fn permitted(turn: &Turn<'_>, name: &str, arguments: &str) -> Result<(), String> {
    let tool = crate::lifecycle::Tool {
        identity: jobs::identity(turn.registry, None),
        name,
        arguments,
        cwd: jobs::workspace(turn.registry),
    };
    let reserve = jobs::reserve(turn.registry);
    crate::lifecycle::check(reserve, turn.handlers, tool, &[]).await?;
    Ok(())
}

async fn running_jobs(runtime: &Runtime, turn: &Turn<'_>) -> Vec<u64> {
    if !matches!(
        runtime::capability(runtime, "background_list"),
        Some(Capability::Jobs)
    ) {
        return Vec::new();
    }
    if let Err(reason) = permitted(turn, "background_list", "{}").await {
        tracing::debug!(%reason, "Job list unavailable");
        return Vec::new();
    }
    jobs::running_ids(turn.registry).await
}

async fn current_plan(runtime: &Runtime, turn: &Turn<'_>) -> Result<Option<String>, Error> {
    if !matches!(runtime::capability(runtime, "read"), Some(Capability::Read)) {
        return Ok(None);
    }
    if let Err(reason) = permitted(turn, "read", r#"{"path":"PLAN.md"}"#).await {
        tracing::debug!(%reason, "Plan unavailable");
        return Ok(None);
    }
    let path = match jobs::workspace(turn.registry) {
        Some(root) => root.join("PLAN.md"),
        None => std::path::PathBuf::from("PLAN.md"),
    };
    let plan = crate::local_text::bounded(&path, 64 * 1024)
        .await?
        .filter(|text| !text.trim().is_empty());
    Ok(plan)
}

async fn project(
    active: &Assembled,
    directory: Option<&std::path::Path>,
    input: &Conversation,
    turn: &Turn<'_>,
    projection: Projection,
    answered: usize,
) -> Result<handoff::Projection, Error> {
    let target = input.journal.target.as_ref();
    let reader = runtime::transcript_reader(&active.runtime);
    let reference = match projection {
        Projection::Transcript => {
            let jobs = running_jobs(&active.runtime, turn).await;
            let facts = handoff::Facts {
                jobs,
                session: target
                    .filter(|_| reader.is_some())
                    .map(|location| location.id.as_str()),
                subagents: subagents(&active.runtime, turn).await?,
            };
            let selected = handoff::projection(directory, facts).await?;
            return Ok(selected);
        }
        Projection::Role(selected) => return Ok(selected),
        Projection::Latest(reference) => reference,
    };
    let Some(location) = target else {
        let reason = "Handoff requires a saved conversation".to_owned();
        let error = Error::Context(reason);
        return Err(error);
    };
    let source = directory.map(|path| path.join(handoff::FILE));
    let path = source.as_deref();
    let Some(reader) = reader else {
        let reason = "Handoff requires permission to read the saved conversation".to_owned();
        let error = Error::Context(reason);
        return Err(error);
    };
    let referenced = reference.is_some();
    let id = match reference {
        Some(id) if crate::identity::uuid(&id) => id.to_ascii_lowercase(),
        Some(_) => {
            let error = Error::Storage(crate::sessions::Error::InvalidId);
            return Err(error);
        }
        None => location.id.clone(),
    };
    let arguments = serde_json::json!({"id":id,"page":-1_i64}).to_string();
    permitted(turn, reader, &arguments)
        .await
        .map_err(Error::Context)?;
    let (entries, older) = if id == location.id {
        archive::latest(input, answered, path).await?
    } else {
        let saved = crate::sessions::find(&location.root, &location.project, &id).await?;
        let end = saved.history.len();
        archive::latest(&saved, end, path).await?
    };
    let turns = entries
        .iter()
        .filter(|_| id == location.id)
        .map(|entry| entry.turn)
        .collect();
    let roster = subagents(&active.runtime, turn).await?;
    let event = ContextEvent::ResumeSaved {
        reference: referenced,
        entries,
        older,
        plan: current_plan(&active.runtime, turn).await?,
        id,
        reader: reader.to_owned(),
        workers: serde_json::from_value(roster)?,
        jobs: running_jobs(&active.runtime, turn).await,
    };
    let message = handoff::prompt(path, event).await?;
    let restored = handoff::Projection {
        inline: Some(turns),
        message,
        roles: std::collections::BTreeSet::new(),
    };
    Ok(restored)
}

async fn compact(
    active: &Assembled,
    directory: Option<&std::path::Path>,
    input: &mut Conversation,
    answered: usize,
    turn: &Turn<'_>,
    projection: Projection,
) -> Result<(), Error> {
    if let Some(reason) = active.restriction.clone() {
        let error = Error::Context(reason);
        return Err(error);
    }
    let projection = project(active, directory, input, turn, projection, answered).await?;
    let message = if let Some(turns) = projection.inline {
        serde_json::json!({"role":"developer","content":projection.message,"inline_context":turns})
    } else {
        serde_json::json!({"role":"developer","content":projection.message})
    };
    let cut = context::projection(input, answered, projection.roles);
    let visible = context::projected(input, &cut).chain([&message]);
    let restored = handoff::size(visible);
    if handoff::due(
        directory,
        ContextEvent::Projected {
            bytes: restored,
            window: turn.context,
        },
    )
    .await?
    {
        let reason = handoff::oversized(directory).await?;
        let error = Error::Context(reason);
        return Err(error);
    }
    crate::sessions::publish_projection(input, cut, message).await?;
    Ok(())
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
    steering::pop(queue, |message, rows| {
        let text = message.clone();
        delivered = Some(text);
        let (user, event) = if rows.is_empty() {
            let user = serde_json::json!({"role":"user","content":message});
            (user, Update::Steered(message))
        } else {
            let user = serde_json::json!({"role":"user","content":message,"display_badges":rows});
            (user, Update::SteeredCards(rows))
        };
        input.history.push(user);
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
) -> Result<String, Error> {
    if items.is_empty() {
        let text = completed_text(streamed);
        return Ok(text);
    }
    if streamed.is_empty() {
        deliver_messages(items, output).await?;
    }
    let text = completed_text(items);
    Ok(text)
}

async fn deliver_messages(
    items: &[serde_json::Value],
    output: &mpsc::Sender<Update>,
) -> Result<(), Error> {
    let messages = items
        .iter()
        .filter_map(assistant_text)
        .filter(|text| !text.is_empty());
    for text in messages {
        output.send(Update::MessageStart).await?;
        let update = Update::MessageUpdate(text);
        output.send(update).await?;
        output.send(Update::MessageEnd).await?;
    }
    Ok(())
}

fn completed_text(items: &[serde_json::Value]) -> String {
    let mut messages = items.iter().filter_map(assistant_text);
    let Some(answer) = messages.next_back() else {
        return String::new();
    };
    answer
}

fn assistant_text(item: &serde_json::Value) -> Option<String> {
    if item.get("role")?.as_str()? != "assistant" {
        return None;
    }
    let text = match item.get("content") {
        Some(serde_json::Value::String(value)) => value.clone(),
        Some(serde_json::Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| part.get("text")?.as_str())
            .collect(),
        _ => String::new(),
    };
    Some(text)
}

async fn check_delivery(worker: bool, registry: &jobs::Registry) -> Result<(), Error> {
    if worker {
        let failures = jobs::take_worker_failures(registry).await;
        if !failures.is_empty() {
            let reason = failures.join("; ");
            let failure = Error::Undelivered(reason);
            return Err(failure);
        }
    }
    Ok(())
}

async fn job_messages(
    worker: bool,
    registry: &jobs::Registry,
    steering: &Steering,
    input: &mut Conversation,
    output: &mpsc::Sender<Update>,
) -> Result<usize, Error> {
    if !worker {
        let pending = jobs::pending(registry).await.is_some();
        let count = usize::from(pending);
        return Ok(count);
    }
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
async fn completion_notice(
    runtime: &mut Runtime,
    notices: Option<&(u64, String)>,
) -> Result<Option<serde_json::Value>, Error> {
    if let Some((_, report)) = notices {
        let content = runtime::job_notice(runtime, report).await?;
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
    let next = runtime::schedule(runtime, remaining, waiting).await?;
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
    let policy = Policy {
        response_timeout: None,
        resume: false,
        retries: 0,
        strategy: crate::edit::Strategy::All,
    };
    let task = run_turn(client, local_port, provider, input, output, turn, policy);
    let reply = Box::pin(task).await?;
    Ok(reply.metrics)
}

async fn record_round(
    runtime: &mut Runtime,
    input: &mut Conversation,
    mut record: Record,
    metrics: &mut Metrics,
    start: usize,
    mut items: Vec<serde_json::Value>,
) -> Result<Vec<Invocation>, Error> {
    let mut calls = Vec::new();
    if !items.is_empty() {
        let mut entries = Vec::new();
        for (offset, item) in items.iter().enumerate() {
            if let Some((call, entry)) = runtime::invocation(runtime, item).await? {
                let invocation = serde_json::from_value(call)?;
                calls.push(invocation);
                entries.push((start + offset, entry));
            }
        }
        input.history.truncate(start);
        input.journal.records.extend(entries);
        input.history.append(&mut items);
    }
    record.usage.clone_from(&metrics.reported);
    if let Some(observer) = &input.experiment {
        crate::experiment::request(observer, &record);
    }
    let event = serde_json::to_value(&record)?;
    input.journal.events.push(event);
    let request = record.clone();
    input.journal.requests.push(request);
    metrics.missed = requests::missed(&input.journal.requests);
    metrics.cache.push(record);
    input.last_input_tokens = metrics.usage.as_ref().and_then(requests::input);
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

pub async fn record_jobs(
    registry: &jobs::Registry,
    input: &mut Conversation,
) -> Result<bool, crate::sessions::Error> {
    let snapshot = jobs::snapshot(registry).await;
    let calls = jobs::operations(&snapshot);
    drop(snapshot);
    crate::sessions::record_operations(input, &calls)
}

async fn execute(
    runtime: &mut Runtime,
    call: Invocation,
    turn: &Turn<'_>,
    metrics: &Metrics,
    input: &mut Conversation,
    output: &mpsc::Sender<Update>,
) -> Result<(), Error> {
    let registry = turn.registry;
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
    let interrupted = events::Event::ToolEnd {
        call: id.clone(),
        tool: tool.clone(),
        output: String::from("Interrupted"),
        status: serde_json::to_value(Status::Cancelled)?,
    };
    let mut settlement = scopeguard::guard(interrupted, |event| events::emit(emitter, &event));
    let clock = std::time::Instant::now();
    let (result, content) = run(runtime, call, turn, metrics, input, output).await?;
    *settlement = events::Event::ToolEnd {
        call: id.clone(),
        tool: tool.clone(),
        output: content.content.clone(),
        status: serde_json::to_value(content.status)?,
    };
    let duration = clock.elapsed().as_millis();
    if let Some(observer) = &input.experiment {
        crate::experiment::tool(observer, &id, &tool, content.status, duration);
    }
    let event = pank_gleam::contracts::provider::Event::ResultEntry {
        id: id.clone(),
        content: crate::images::content(&content.content, &content.images),
        elapsed: i64::try_from(duration).map_err(|error| {
            tracing::error!(%error);
            runtime::Error::Action("duration")
        })?,
        status: serde_json::to_value(content.status)?,
        details: serde_json::to_value(&content.details)?,
    };
    let adapter = runtime::policy(runtime);
    let record = runtime::record(adapter, event).await?;
    let index = input.history.len();
    input.journal.records.insert(index, record);
    input.history.push(result);
    record_jobs(registry, input).await?;
    crate::sessions::flush(input, false).await?;
    drop(settlement);
    Ok(())
}

async fn run_calls(
    runtime: &mut Runtime,
    invocations: Vec<Invocation>,
    turn: &Turn<'_>,
    metrics: &Metrics,
    input: &mut Conversation,
    output: &mpsc::Sender<Update>,
) -> Result<usize, Error> {
    let emitter = jobs::emitter(turn.registry);
    let steering = &turn.steering;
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
        execute(runtime, call, turn, metrics, input, output).await?;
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
    policy: Policy,
) -> Result<Reply, Error> {
    let emitter = jobs::emitter(turn.registry);
    events::select_model(emitter, provider, turn.context);
    let running = events::begin_turn(emitter, turn.origin);
    announce_submission(emitter, input);
    let result = tokio::select! {
        result = converse(client, local_port, provider, input, output, turn, policy) => result,
        () = events::cancelled(emitter) => Err(Error::Cancelled),
    };
    let outcome = match &result {
        Ok(_) => events::Outcome::Done,
        Err(error) => interruption(error),
    };
    events::end_turn(running, outcome);
    result
}

fn delegated(agent: &Agent<'_>) -> bool {
    matches!(agent, Agent::Delegated(_))
}

async fn attempt(
    link: &Link<'_>,
    turn: &Turn<'_>,
    runtime: &mut Runtime,
    input: &mut Conversation,
    (guard, metrics): (&mut Option<Guard>, &mut Metrics),
    notes: Notes<'_>,
    trace: &mut diagnostics::Request,
) -> Result<(Round, Record), Error> {
    let output = link.output;
    let pending = request(link, turn, runtime, input, guard, notes);
    let (source, record) = observe(trace, Stage::Send, pending).await?;
    let progress = turn.progress.as_ref();
    report_accepted(progress, output).await?;
    let emitter = jobs::emitter(turn.registry);
    events::emit(emitter, &events::Event::RequestAccepted);
    let origin = (source, guard.as_ref());
    let receiving = receive(runtime, link, origin, metrics, input);
    let round = observe(trace, Stage::Stream, receiving).await?;
    Ok((round, record))
}

async fn discard(
    history: &mut Vec<serde_json::Value>,
    start: usize,
    output: &mpsc::Sender<Update>,
) -> Result<(), Error> {
    let partial = history
        .drain(start..)
        .filter_map(|item| assistant_text(&item))
        .collect::<Vec<_>>();
    if !partial.is_empty() {
        let update = Update::Discarded(partial);
        output.send(update).await?;
    }
    Ok(())
}

async fn wait(retry: retry::Retry, output: &mpsc::Sender<Update>) -> Result<(), Error> {
    let until = retry.until;
    let delay = Delay::Retrying(retry);
    let update = Update::Waiting(delay);
    output.send(update).await?;
    tokio::time::sleep_until(until).await;
    Ok(())
}

async fn hold(
    link: &Link<'_>,
    emitter: &Emitter,
    steering: &Steering,
    runtime: &mut Runtime,
    rejected: Rejected,
) -> Result<Wake, Error> {
    let Rejected {
        observed,
        rejections,
        resets_at,
    } = rejected;
    let name = &link.provider.name;
    let label = runtime::label(runtime, link.provider)?;
    let pause = pause::schedule(label, resets_at, rejections)?;
    let until = pause.until;
    let delay = Delay::Paused(pause);
    let update = Update::Waiting(delay);
    link.output.send(update).await?;
    let wake = tokio::select! {
        () = steering::ready(steering) => Wake::Steered,
        () = pause::elapsed(until) => Wake::Reset,
        renewed = events::renewed(emitter, name, observed) => renewed.map(|()| Wake::Renewed)?,
        choice = events::reselected(emitter, link.provider) => Wake::Switched(choice?),
    };
    let reason = match &wake {
        Wake::Renewed => "account",
        Wake::Reset => "reset",
        Wake::Steered => "message",
        Wake::Switched(_) => "model",
    };
    tracing::info!(event = "request_resumed", reason);
    link.output.send(Update::Resumed).await?;
    Ok(wake)
}

async fn complete_round(
    link: &Link<'_>,
    turn: &Turn<'_>,
    runtime: &mut Runtime,
    input: &mut Conversation,
    (guard, metrics): (&mut Option<Guard>, &mut Metrics),
    notes: Notes<'_>,
) -> Result<Completion, Error> {
    let start = input.history.len();
    let emitter = jobs::emitter(turn.registry);
    let mut trace = diagnostics::begin("reply", link.provider);
    let mut rejections = 0;
    let mut retried = 0;
    loop {
        let observed = events::renewal(emitter, &link.provider.name);
        let state = (&mut *guard, &mut *metrics);
        let attempting = attempt(link, turn, runtime, input, state, notes, &mut trace);
        let error = match Box::pin(attempting).await {
            Ok((round, record)) => {
                events::emit(
                    emitter,
                    &events::Event::AttemptEnd {
                        outcome: events::Outcome::Done,
                    },
                );
                diagnostics::complete(trace);
                let completion = Completion::Finished(round, record);
                return Ok(completion);
            }
            Err(error) => {
                events::emit(
                    emitter,
                    &events::Event::AttemptEnd {
                        outcome: interruption(&error),
                    },
                );
                error
            }
        };
        if let Some(resets_at) = reset_time(&error).filter(|_| link.resume) {
            discard(&mut input.history, start, link.output).await?;
            *guard = None;
            rejections += 1;
            retried = 0;
            let rejected = Rejected {
                observed,
                rejections,
                resets_at,
            };
            let span = diagnostics::enter(&mut trace, Stage::Response);
            let holding = hold(link, emitter, &turn.steering, runtime, rejected).instrument(span);
            match holding.await? {
                Wake::Renewed => rejections = 0,
                Wake::Reset => {}
                Wake::Steered => {
                    for _ in 0..steering::waiting(&turn.steering) {
                        deliver_steering(emitter, input, link.output, &turn.steering).await?;
                    }
                    return Ok(Completion::Steered);
                }
                Wake::Switched(choice) => {
                    let completion = Completion::Switched(choice);
                    return Ok(completion);
                }
            }
            continue;
        }
        let Some(cause) = transient(&error).filter(|_| retried < link.retries) else {
            return Err(error);
        };
        retried += 1;
        discard(&mut input.history, start, link.output).await?;
        let requested = requested_delay(&error);
        let span = diagnostics::enter(&mut trace, cause.stage);
        let retry = span.in_scope(|| retry::schedule(retried, link.retries, cause, requested))?;
        wait(retry, link.output).await?;
    }
}

fn permitted_retries(
    runtime: &mut Runtime,
    provider: &Provider,
    policy: Policy,
) -> Result<u32, Error> {
    if runtime::is_process(runtime, provider)? || runtime::is_acp(runtime, provider)? {
        return Ok(0);
    }
    Ok(policy.retries)
}

async fn flush_calls(input: &mut Conversation, count: usize) -> Result<(), Error> {
    if count > 0 {
        crate::sessions::flush(input, false).await?;
    }
    Ok(())
}

async fn after_round(
    runtime: &mut Runtime,
    calls: Vec<Invocation>,
    turn: &Turn<'_>,
    metrics: &Metrics,
    input: &mut Conversation,
    output: &mpsc::Sender<Update>,
) -> Result<runtime::Round, Error> {
    let count = calls.len();
    flush_calls(input, count).await?;
    let mut messages = run_calls(runtime, calls, turn, metrics, input, output).await?;
    if count == 0 && messages == 0 {
        let worker = delegated(&turn.agent);
        messages = job_messages(worker, turn.registry, &turn.steering, input, output).await?;
    }
    runtime::round_action(runtime, count, messages)
        .await
        .map_err(Error::from)
}

async fn converse(
    client: &reqwest::Client,
    local_port: Option<u16>,
    provider: &Provider,
    input: &mut Conversation,
    output: &mpsc::Sender<Update>,
    mut turn: Turn<'_>,
    policy: Policy,
) -> Result<Reply, Error> {
    let started = time::Instant::now();
    let handlers = turn.handlers;
    let registry = turn.registry;
    let mut metrics = Metrics::default();
    let directory = handlers.and_then(std::path::Path::parent);
    let emitter = jobs::emitter(registry);
    events::settle(emitter).await?;
    let strategy = policy.strategy;
    let mut selected = provider.clone();
    let mut active = assemble(directory, emitter, &turn, &selected, strategy).await?;
    let mut answered = context::unanswered(input);
    let mut note = reminder(input, handlers).await?;
    let worker = delegated(&turn.agent);
    let mut guard = None;
    let workspace = worker.then_some(registry).and_then(jobs::workspace);
    let (text, revision) = loop {
        check_delivery(worker, registry).await?;
        if hand_off(&active, directory, input, answered, &turn, output).await? {
            guard = None;
            note = None;
        }
        let runtime = &mut active.runtime;
        let notices = jobs::for_request(registry).await;
        let notice = notices.as_ref();
        let completion = completion_notice(runtime, notice).await?;
        let notes = Notes {
            completion: completion.as_ref(),
            reminder: note.as_ref(),
            started,
        };
        let retries = permitted_retries(runtime, &selected, policy)?;
        let link = Link {
            client,
            local_port,
            output,
            provider: &selected,
            response_timeout: policy.response_timeout,
            resume: policy.resume,
            retries,
        };
        let start = input.history.len();
        let state = (&mut guard, &mut metrics);
        let revision = crate::review::capture(workspace).await;
        let completing = complete_round(&link, &turn, runtime, input, state, notes);
        let (Round { items, session }, mut record) = match completing.await? {
            Completion::Finished(round, record) => (round, record),
            Completion::Steered => continue,
            Completion::Switched(choice) => {
                turn.context = choice.context;
                selected = choice.provider;
                active = assemble(directory, emitter, &turn, &selected, strategy).await?;
                let selection = selected.clone();
                let switched = Box::new(selection);
                let update = Update::Switched(switched);
                output.send(update).await?;
                continue;
            }
        };
        answered = start;
        let end = input.history.len();
        let streamed = input.history.get(start..end).ok_or(Error::Interrupted)?;
        let received = time::SystemTime::now().duration_since(time::UNIX_EPOCH)?;
        let reply_text = round_text(&items, streamed, output).await?;
        let seconds = received.as_secs();
        record.received = (!reply_text.trim().is_empty()).then_some(seconds);
        let calls = record_round(runtime, input, record, &mut metrics, start, items).await?;
        if let Some(identity) = session {
            agent::finish(input, &selected, identity)?;
        }
        let spoken = reply_text.clone();
        announce(emitter, "assistant", spoken);
        if let Some((through, _)) = notices {
            jobs::acknowledge(registry, through).await;
        }
        if let Some(channel) = &turn.progress {
            channel.send_modify(|current| current.clone_from(&metrics));
        }
        match after_round(runtime, calls, &turn, &metrics, input, output).await? {
            runtime::Round::Continue => {}
            runtime::Round::Finish => break (reply_text, revision),
        }
    };
    check_delivery(worker, registry).await?;
    let review = review_plans(&active.runtime, &turn, input);
    Box::pin(review).await?;
    let reply = Reply {
        metrics,
        revision,
        text,
    };
    Ok(reply)
}
