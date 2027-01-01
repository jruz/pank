//! A per-Pank registry, shared by the UI and all tool rounds, never serialized.
use crate::{command_alerts as alerts, command_output as output};
use pank_gleam::contracts::tools::Event as Policy;

use crate::{
    events::{self, Emitter, Event},
    hooks, lifecycle,
    operation::{self, Calls, Change, Operation, Outcome},
    shell, tool_policy,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    sync::{Mutex, Notify, oneshot, watch},
};

const ATOMIC_BYTES: usize = 512;
const INPUT_TOOL: &str = "background_input";
const RETAIN: usize = 32;
const TAIL: usize = 4096;

struct Prompt {
    inspected: bool,
    version: Arc<()>,
}

struct Pipe {
    cwd: Option<PathBuf>,
    prompt: Option<Prompt>,
    stream: std::sync::Weak<tokio::process::ChildStdin>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct InputRequest {
    blocked: String,
    id: u64,
    line: String,
    number: std::num::NonZeroUsize,
}

pub type Registry = Arc<Scope>;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct WorkerId(String);

#[derive(Clone, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
enum Owner {
    #[default]
    Main,
    Worker(WorkerId),
}

#[derive(Clone)]
struct Invocation {
    call: String,
    tool: String,
}

#[derive(Clone)]
struct Tracking {
    index: usize,
    invocation: Invocation,
    owner: Owner,
}

#[derive(Debug)]
pub struct Notice {
    pub call: Option<String>,
    pub text: String,
}

#[derive(Default)]
pub struct Scope {
    changes: watch::Sender<usize>,
    cwd: Option<PathBuf>,
    enabled: BTreeMap<String, String>,
    events: Emitter,
    invocation: Option<Invocation>,
    owner: Owner,
    previews: crate::ast_edit::Previews,
    reserve: Arc<hooks::Reserve>,
    shared: Arc<Mutex<Jobs>>,
}

struct Report {
    id: u64,
    sequence: u64,
    text: String,
}

#[derive(Default)]
struct Inbox {
    attempted: u64,
    delivery: VecDeque<Report>,
    notifications: VecDeque<(u64, Result<Notice, Error>)>,
    sequence: u64,
}

pub struct Snapshot<'registry> {
    jobs: tokio::sync::MutexGuard<'registry, Jobs>,
    registry: &'registry Registry,
}

#[derive(Default)]
struct Jobs {
    archives: BTreeMap<Owner, output::Archive>,
    completed: VecDeque<Job>,
    inboxes: BTreeMap<Owner, Inbox>,
    next: u64,
    operations: BTreeMap<Owner, Arc<Calls>>,
    ready: Arc<Notify>,
    running: Vec<Job>,
}

pub type Task = futures_util::future::BoxFuture<'static, Result<String, String>>;

enum Prepared {
    Shell(ShellSpec),
    Tool(String, Task),
}

struct Batch {
    commands: BTreeMap<usize, Prepared>,
    rejected: BTreeMap<usize, String>,
}

struct Approved {
    batch: Batch,
    interval_ms: u64,
    mode: String,
    requires_delivery: bool,
    timeout: u64,
}

struct Job {
    commands: BTreeMap<usize, Process>,
    file: Option<PathBuf>,
    foreground: Option<oneshot::Sender<Self>>,
    id: u64,
    mode: String,
    owner: Owner,
    requires_delivery: bool,
    stopped: bool,
}

#[derive(serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum State {
    Exited { code: i32, millis: u128 },
    Failed { reason: String },
    Interrupted { signal: String },
    LaunchFailed { reason: String },
    Running,
    Stopped,
}

struct Process {
    cancel: Option<oneshot::Sender<()>>,
    elapsed: Option<std::time::Duration>,
    input: Option<Pipe>,
    outcome: State,
    spec: ShellSpec,
    started: std::time::Instant,
    tail: VecDeque<u8>,
    tracking: Option<Tracking>,
    watch: alerts::Watch,
}

#[derive(serde::Deserialize)]
struct CommandFields {
    #[serde(rename = "alert")]
    _alert: Option<serde::de::IgnoredAny>,
    #[serde(rename = "arguments")]
    _arguments: Option<serde::de::IgnoredAny>,
    #[serde(rename = "command")]
    _command: Option<serde::de::IgnoredAny>,
    #[serde(rename = "cwd")]
    _cwd: Option<serde::de::IgnoredAny>,
    #[serde(rename = "interactive")]
    _interactive: Option<serde::de::IgnoredAny>,
    #[serde(rename = "ready")]
    _ready: Option<serde::de::IgnoredAny>,
    #[serde(rename = "tool")]
    _tool: Option<serde::de::IgnoredAny>,
}

#[derive(serde::Deserialize)]
struct BatchFields {
    #[serde(rename = "commands")]
    _commands: Vec<CommandFields>,
    #[serde(rename = "timeout")]
    _timeout: Option<serde::de::IgnoredAny>,
}

#[derive(serde::Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Spec {
    Shell(ShellSpec),
    Tool {
        tool: String,
        #[serde(deserialize_with = "tool_arguments")]
        arguments: String,
    },
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ShellSpec {
    #[serde(default, deserialize_with = "alerts::pattern")]
    alert: Option<regex::Regex>,
    command: String,
    cwd: Option<PathBuf>,
    #[serde(default)]
    interactive: bool,
    #[serde(default, deserialize_with = "alerts::pattern")]
    ready: Option<regex::Regex>,
    #[serde(skip)]
    search: Option<crate::search::Command>,
}

#[derive(serde::Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Cancel { id: u64 },
    Input(InputRequest),
    Inspect { id: u64 },
    Launch(Launch),
    Notice { text: String },
    Snapshot { include_completed: bool },
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Launch {
    interval_ms: u64,
    mode: String,
    request: Request,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    commands: Vec<Spec>,
    #[serde(default, deserialize_with = "shell::explicit_timeout")]
    timeout: Option<u64>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Delivery {
    model: Option<String>,
    ui: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Denied(String),
    #[error("Shell result unavailable")]
    Disconnected(#[from] oneshot::error::RecvError),
    #[error("{path}: {reason}")]
    Foreground { path: String, reason: String },
    #[error("Cannot send Bash input: {0}")]
    Input(#[from] nix::errno::Errno),
    #[error("agent.gleam: {0}")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Output(#[from] output::Error),
    #[error("Invalid prompt pattern: {0}")]
    Pattern(#[from] regex::Error),
    #[error("agent.gleam: {0}")]
    Policy(std::io::Error),
    #[error(transparent)]
    Search(#[from] crate::search::Error),
    #[error(transparent)]
    Shell(#[from] shell::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum ShutdownError {
    #[error("{0}")]
    Delivery(String),
    #[error("background job shutdown timed out after 2 seconds")]
    Timeout,
}

#[must_use]
pub fn worker(parent: &Registry, key: &str, events: Emitter) -> Registry {
    let cwd = parent.cwd.clone();
    worker_in(parent, key, events, cwd)
}

#[must_use]
pub fn worker_in(parent: &Registry, key: &str, events: Emitter, cwd: Option<PathBuf>) -> Registry {
    let name = key.to_owned();
    let id = WorkerId(name);
    let scope = Scope {
        changes: parent.changes.clone(),
        cwd,
        enabled: BTreeMap::new(),
        events,
        invocation: None,
        owner: Owner::Worker(id),
        previews: crate::ast_edit::Previews::default(),
        reserve: Arc::clone(&parent.reserve),
        shared: Arc::clone(&parent.shared),
    };
    Arc::new(scope)
}

#[must_use]
pub fn main(jobs: &Registry, events: Emitter) -> Registry {
    let scope = Scope {
        changes: jobs.changes.clone(),
        cwd: None,
        enabled: BTreeMap::new(),
        events,
        invocation: None,
        owner: Owner::Main,
        previews: crate::ast_edit::Previews::default(),
        reserve: Arc::clone(&jobs.reserve),
        shared: Arc::clone(&jobs.shared),
    };
    Arc::new(scope)
}

#[must_use]
pub fn invocation(
    registry: &Registry,
    call: &str,
    tool: &str,
    enabled: BTreeMap<String, String>,
) -> Registry {
    let source = Invocation {
        call: call.to_owned(),
        tool: tool.to_owned(),
    };
    let scope = Scope {
        changes: registry.changes.clone(),
        cwd: registry.cwd.clone(),
        enabled,
        events: registry.events.clone(),
        invocation: Some(source),
        owner: registry.owner.clone(),
        previews: registry.previews.clone(),
        reserve: Arc::clone(&registry.reserve),
        shared: Arc::clone(&registry.shared),
    };
    Arc::new(scope)
}

#[must_use]
pub fn identity<'call>(
    registry: &'call Registry,
    call: Option<&'call str>,
) -> lifecycle::Identity<'call> {
    let session = events::session(&registry.events);
    lifecycle::Identity {
        session: (!session.is_empty()).then_some(session),
        call: call.or_else(|| {
            registry
                .invocation
                .as_ref()
                .map(|source| source.call.as_str())
        }),
    }
}

#[must_use]
pub fn workspace(registry: &Registry) -> Option<&Path> {
    registry.cwd.as_deref()
}

#[must_use]
pub fn previews(registry: &Registry) -> &crate::ast_edit::Previews {
    &registry.previews
}

#[must_use]
pub fn reserve(registry: &Registry) -> &Arc<hooks::Reserve> {
    &registry.reserve
}

#[must_use]
pub fn subscribe(registry: &Registry) -> watch::Receiver<usize> {
    registry.changes.subscribe()
}

#[must_use]
pub fn emitter(registry: &Registry) -> &Emitter {
    &registry.events
}

async fn policy<T>(file: Option<&Path>, event: Policy) -> Result<T, Error>
where
    T: serde::de::DeserializeOwned,
{
    tool_policy::request(file, event)
        .await
        .map_err(Error::Policy)
}
fn active(process: &Process) -> bool {
    matches!(process.outcome, State::Running)
}

fn row(job: &Job, output: bool) -> Value {
    let rows = job
        .commands
        .iter()
        .map(|(index,process)| {
            let reference=format!("job://{}/{}",job.id,index+1);
            let elapsed=match process.elapsed {Some(duration)=>duration.as_millis(),None=>process.started.elapsed().as_millis()};
            let tail = output.then(|| {
                let bytes = process.tail.iter().copied().collect::<Vec<_>>();
                let text = String::from_utf8_lossy(&bytes);
                let skip=text.chars().count().saturating_sub(TAIL);
text.chars().skip(skip).collect::<String>()
            });
            json!({"number":index+1,"ref":reference,"elapsed":elapsed,"state":process.outcome,"command":process.spec.command,"output":tail})
        })
        .collect::<Vec<_>>();
    let active = job.commands.values().any(active);
    let failures = failures(job);
    json!({"id": job.id, "commands":rows, "active":active,"failures":failures})
}

async fn append(registry: &Registry, key: (u64, usize), file: &Arc<std::fs::File>, bytes: &[u8]) {
    let mut jobs = registry.shared.lock().await;
    if let Some(log) = jobs
        .archives
        .get_mut(&registry.owner)
        .and_then(|archive| archive.get_mut(&key.0))
        .and_then(|logs| logs.get_mut(&key.1))
    {
        output::publish(log, file, bytes);
    }
    if let Some(job) = jobs.running.iter_mut().find(|job| job.id == key.0)
        && let Some(process) = job.commands.get_mut(&key.1)
    {
        let interactive = process.input.as_mut().is_some_and(observe_prompt);
        process.tail.extend(bytes);
        let excess = process.tail.len().saturating_sub(TAIL * 4);
        process.tail.drain(..excess);
        if !job.stopped {
            let alert = process.spec.alert.as_ref();
            let mut matches =
                alerts::observe(&mut process.watch, &mut process.spec.ready, alert, bytes);
            if interactive {
                matches.push(("interactive", String::new()));
            }
            let policy_path = job.file.clone();
            drop(jobs);
            let path = policy_path.as_deref();
            for event in matches {
                deliver_alert(registry, key, path, event).await;
            }
        }
    }
}

async fn drain(
    file: &Arc<std::fs::File>,
    writer: &Mutex<tokio::fs::File>,
    mut reader: impl tokio::io::AsyncRead + Unpin,
    registry: &Registry,
    key: (u64, usize),
) -> std::io::Result<()> {
    let mut bytes = [0_u8; 4096];
    loop {
        let size = reader.read(&mut bytes).await?;
        if size == 0 {
            break;
        }
        if let Some(chunk) = bytes.get(..size) {
            let mut destination = writer.lock().await;
            destination.write_all(chunk).await?;
            destination.flush().await?;
            append(registry, key, file, chunk).await;
            drop(destination);
        }
    }
    Ok(())
}

fn exited(status: std::process::ExitStatus, elapsed: std::time::Duration) -> State {
    use std::os::unix::process::ExitStatusExt as _;
    if let Some(code) = status.code() {
        return State::Exited {
            code,
            millis: elapsed.as_millis(),
        };
    }
    let signal = match status.signal().map(nix::sys::signal::Signal::try_from) {
        Some(Ok(value)) => value.to_string(),
        Some(Err(_)) | None => status.to_string(),
    };
    State::Interrupted { signal }
}

fn command_directory(registry: &Registry, spec: &ShellSpec) -> Option<PathBuf> {
    match (workspace(registry), spec.cwd.as_deref()) {
        (Some(base), Some(directory)) => {
            let resolved = base.join(directory);
            Some(resolved)
        }
        (base, directory) => directory.or(base).map(Path::to_owned),
    }
}

fn tool_arguments<'de, D>(input: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let fields: serde_json::Map<String, Value> = serde::Deserialize::deserialize(input)?;
    let object = Value::Object(fields);
    let arguments = object.to_string();
    Ok(arguments)
}

fn input_enabled(registry: &Registry) -> bool {
    registry.enabled.contains_key(INPUT_TOOL) && registry.enabled.contains_key("bash")
}

fn pipe(stream: &Arc<tokio::process::ChildStdin>, cwd: Option<PathBuf>) -> Pipe {
    Pipe {
        cwd,
        stream: Arc::downgrade(stream),
        prompt: None,
    }
}

fn observe_prompt(pipe: &mut Pipe) -> bool {
    let current = Prompt {
        inspected: false,
        version: Arc::new(()),
    };
    pipe.prompt
        .replace(current)
        .is_none_or(|prior| prior.inspected)
}

fn unavailable() -> Error {
    let reason = "No live interactive Bash prompt for this command".to_owned();
    Error::Denied(reason)
}

fn target<'jobs>(
    jobs: &'jobs mut Jobs,
    registry: &Registry,
    request: &InputRequest,
) -> Result<&'jobs mut Process, Error> {
    let index = request.number.get() - 1;
    jobs.running
        .iter_mut()
        .find(|job| job.id == request.id && visible(registry, job) && !job.stopped)
        .and_then(|job| job.commands.get_mut(&index))
        .filter(|process| active(process))
        .ok_or_else(unavailable)
}

async fn prompt(
    registry: &Registry,
    request: &InputRequest,
) -> Result<(Option<PathBuf>, Arc<()>), Error> {
    let blocked = regex::Regex::new(&request.blocked)?;
    let mut jobs = registry.shared.lock().await;
    let process = target(&mut jobs, registry, request)?;
    let pipe = process.input.as_ref().ok_or_else(unavailable)?;
    let prompt = pipe.prompt.as_ref().ok_or_else(unavailable)?;
    let current = Arc::clone(&prompt.version);
    pipe.stream.upgrade().ok_or_else(unavailable)?;
    let bytes = process.tail.make_contiguous();
    let output = String::from_utf8_lossy(bytes);
    if blocked.is_match(&output) {
        let reason = "Cannot answer credential prompts".to_owned();
        let error = Error::Denied(reason);
        return Err(error);
    }
    let cwd = pipe.cwd.clone();
    drop(jobs);
    Ok((cwd, current))
}

fn write(pipe: &mut Pipe, prompt: &Arc<()>, line: &str) -> Result<(), Error> {
    let current = pipe.prompt.as_ref().ok_or_else(unavailable)?;
    if !Arc::ptr_eq(&current.version, prompt) {
        let error = unavailable();
        return Err(error);
    }
    let stream = pipe.stream.upgrade().ok_or_else(unavailable)?;
    let message = format!("{line}\n");
    let bytes = message.as_bytes();
    let written = nix::unistd::write(&*stream, bytes)?;
    pipe.prompt = None;
    if written != message.len() {
        let error = unavailable();
        return Err(error);
    }
    Ok(())
}

async fn send_input(
    registry: &Registry,
    file: Option<&Path>,
    request: InputRequest,
) -> Result<Value, Error> {
    if let Some(source) = &registry.invocation
        && (source.tool != INPUT_TOOL || !input_enabled(registry))
    {
        let error = unavailable();
        return Err(error);
    }
    if request.line.len() >= ATOMIC_BYTES || request.line.chars().any(char::is_control) {
        let reason = "Expected one printable line of at most 511 bytes".to_owned();
        let error = Error::Denied(reason);
        return Err(error);
    }
    let (cwd, current) = prompt(registry, &request).await?;
    let arguments =
        json!({"command":request.line,"cwd":cwd,"id":request.id,"number":request.number})
            .to_string();
    let call = lifecycle::Tool {
        identity: identity(registry, None),
        arguments: &arguments,
        cwd: cwd.as_deref(),
        name: "bash",
    };
    lifecycle::check(&registry.reserve, file, call, &[])
        .await
        .map_err(Error::Denied)?;
    let mut jobs = registry.shared.lock().await;
    let process = target(&mut jobs, registry, &request)?;
    let pipe = process.input.as_mut().ok_or_else(unavailable)?;
    write(pipe, &current, &request.line)?;
    drop(jobs);
    Ok(json!({"sent":request.id,"number":request.number}))
}

fn permitted(registry: &Registry, spec: &Spec) -> bool {
    match spec {
        Spec::Shell(command) => {
            registry.invocation.is_none()
                || if command.interactive {
                    input_enabled(registry)
                } else {
                    registry.enabled.contains_key("bash")
                }
        }
        Spec::Tool { tool, .. } => {
            tool != INPUT_TOOL
                && registry.enabled.contains_key(tool)
                && registry
                    .invocation
                    .as_ref()
                    .is_some_and(|source| source.tool != *tool)
        }
    }
}

fn hook_input<'spec>(
    registry: &Registry,
    spec: &'spec Spec,
) -> (&'spec str, String, Option<PathBuf>) {
    match spec {
        Spec::Shell(command) => {
            let cwd = command_directory(registry, command);
            let request = if command.interactive {
                json!({"command":command.command,"cwd":cwd,"interactive":true})
            } else {
                json!({"command":command.command,"cwd":cwd})
            };
            let arguments = request.to_string();
            ("bash", arguments, cwd)
        }
        Spec::Tool { tool, arguments } => (tool, arguments.clone(), registry.cwd.clone()),
    }
}

async fn preflight<P, F>(
    prepare: P,
    registry: &Registry,
    file: Option<&Path>,
    commands: Vec<Spec>,
) -> Result<Batch, Error>
where
    P: Fn(String, lifecycle::Approved) -> F + Send + Sync,
    F: Future<Output = Result<Option<Task>, String>> + Send,
{
    let checking = operation::start();
    let mut rejected = BTreeMap::new();
    let eligible = commands
        .into_iter()
        .enumerate()
        .filter(|(index, spec)| {
            if permitted(registry, spec) {
                return true;
            }
            let number = index + 1;
            let message = format!("Command {number}: unknown, disabled or recursive tool");
            rejected.insert(*index, message);
            false
        })
        .collect::<Vec<_>>();
    let inputs = eligible
        .iter()
        .map(|(_, spec)| hook_input(registry, spec))
        .collect::<Vec<_>>();
    let calls = inputs
        .iter()
        .map(|(tool, arguments, cwd)| lifecycle::Tool {
            identity: identity(registry, None),
            arguments,
            cwd: cwd.as_deref(),
            name: match registry.enabled.get(*tool) {
                Some(canonical) => canonical,
                None => tool,
            },
        })
        .collect::<Vec<_>>();
    let decisions = lifecycle::batch(&registry.reserve, file, &calls)
        .await
        .map_err(Error::Denied)?;
    let mut approved = BTreeMap::new();
    for ((index, spec), decision) in eligible.into_iter().zip(decisions) {
        let result = async {
            let checked = decision?;
            let name = match &spec {
                Spec::Shell(_) => "bash".to_owned(),
                Spec::Tool { tool, .. } => tool.clone(),
            };
            let label = name.clone();
            if let Some(task) = prepare(name, checked).await? {
                let operation = Prepared::Tool(label, task);
                return Ok(operation);
            }
            match spec {
                Spec::Shell(command) => {
                    let operation = Prepared::Shell(command);
                    Ok(operation)
                }
                Spec::Tool { .. } => {
                    let message = "Use a command entry for Bash".to_owned();
                    Err(message)
                }
            }
        }
        .await;
        match result {
            Ok(operation) => {
                approved.insert(index, operation);
            }
            Err(reason) => {
                let number = index + 1;
                let message = format!("Command {number}: {reason}");
                rejected.insert(index, message);
            }
        }
    }
    if !rejected.is_empty() {
        let mut jobs = registry.shared.lock().await;
        for (&index, reason) in &rejected {
            if let Some(target) = tracking(registry, index) {
                let detail = reason.clone();
                let rejection = Outcome::Rejected(detail);
                let started = checking.clone();
                let denied = operation::settle(started, rejection);
                track(registry, &mut jobs, &target, denied);
            }
        }
    }
    if approved.is_empty() && !rejected.is_empty() {
        let reasons = rejected.into_values().collect::<Vec<_>>();
        let message = reasons.join("\n");
        let error = Error::Denied(message);
        return Err(error);
    }
    Ok(Batch {
        commands: approved,
        rejected,
    })
}

async fn run_tool(registry: &Registry, key: (u64, usize), task: Task) -> std::io::Result<i32> {
    let (file, writer) = output::spool().await?;
    let (code, text) = match task.await {
        Ok(result) => (0_i32, result),
        Err(reason) => (1_i32, reason),
    };
    let writer = Mutex::new(writer);
    let bytes = text.as_bytes();
    drain(&file, &writer, bytes, registry, key).await?;
    Ok(code)
}

fn background_tool(
    registry: &Registry,
    key: (u64, usize),
    task: Task,
    timeout: u64,
    stopped: oneshot::Receiver<()>,
) {
    let registry = Arc::clone(registry);
    let start = std::time::Instant::now();
    let worker = tokio::spawn(async move {
        let duration = std::time::Duration::from_secs(timeout);
        let state = tokio::select! {
            biased;
            _result = stopped => State::Stopped,
            () = tokio::time::sleep(duration), if timeout != 0 => {
                let error = shell::Error::Timeout(timeout);
                State::Failed { reason: error.to_string() }
            },
            result = run_tool(&registry, key, task) => match result {
                Ok(code) => State::Exited { code, millis: start.elapsed().as_millis() },
                Err(error) => State::Failed { reason: error.to_string() },
            },
        };
        let outcome = if matches!(state, State::Exited { code: 0_i32, .. }) {
            Outcome::Success
        } else {
            Outcome::Error
        };
        finish(&registry, key, state, outcome).await;
    });
    drop(worker);
}

fn background(
    registry: &Registry,
    key: (u64, usize),
    spec: &ShellSpec,
    timeout: u64,
    stopped: oneshot::Receiver<()>,
) -> Result<Option<Pipe>, shell::Error> {
    let start = std::time::Instant::now();
    let cwd = command_directory(registry, spec);
    let directory = cwd.as_deref();
    let mut child = match &spec.search {
        Some(search) => {
            let process = crate::search::process(search);
            shell::launch_process(process, directory, false)?
        }
        None => shell::launch_bash(&spec.command, directory, spec.interactive)?,
    };
    let stdin = child.stdin.take().map(Arc::new);
    let pipe = stdin.as_ref().map(|stream| pipe(stream, cwd));
    let registry = Arc::clone(registry);
    let worker = tokio::spawn(async move {
        let supervision =
            shell::supervise(child, stdin, stopped, timeout, async |stdout, stderr| {
                let (file, writer) = output::spool().await?;
                let writer = Mutex::new(writer);
                tokio::try_join!(
                    drain(&file, &writer, stdout, &registry, key),
                    drain(&file, &writer, stderr, &registry, key)
                )?;
                Ok(())
            });
        let result = Box::pin(supervision).await;
        let (label, outcome) = match result {
            Ok(((), status)) => {
                let outcome = if status.success() {
                    Outcome::Success
                } else {
                    Outcome::Error
                };
                let elapsed = start.elapsed();
                (exited(status, elapsed), outcome)
            }
            Err(error) => {
                let state = if matches!(error, shell::Error::Cancelled) {
                    State::Stopped
                } else {
                    State::Failed {
                        reason: error.to_string(),
                    }
                };
                (state, Outcome::Error)
            }
        };
        finish(&registry, key, label, outcome).await;
    });
    drop(worker);
    Ok(pipe)
}

async fn completion(file: Option<&Path>, event: &Value, mode: &str) -> Result<Delivery, Error> {
    let request = Policy::JobComplete {
        row: event.clone(),
        mode: mode.to_owned(),
    };
    policy(file, request).await
}

fn track(registry: &Registry, jobs: &mut Jobs, tracking: &Tracking, operation: Operation) {
    let Tracking {
        index,
        invocation,
        owner,
    } = tracking;
    let change = Change {
        call: invocation.call.clone(),
        index: *index,
        operation,
    };
    events::progress(&registry.events, &invocation.tool, &change);
    let source = owner.clone();
    let calls = jobs.operations.entry(source).or_default();
    Arc::make_mut(calls)
        .entry(change.call)
        .or_default()
        .insert(change.index, change.operation);
    registry.changes.send_modify(|revision| *revision += 1);
}

fn settle(registry: &Registry, jobs: &mut Jobs, tracking: &Tracking, outcome: Outcome) {
    let running = jobs
        .operations
        .get(&tracking.owner)
        .and_then(|calls| calls.get(&tracking.invocation.call))
        .and_then(|operations| operations.get(&tracking.index))
        .cloned();
    if let Some(operation) = running {
        let settled = operation::settle(operation, outcome);
        track(registry, jobs, tracking, settled);
    }
}

async fn finish(registry: &Registry, key: (u64, usize), label: State, outcome: Outcome) {
    let mut jobs = registry.shared.lock().await;
    if let Some(log) = jobs
        .archives
        .get_mut(&registry.owner)
        .and_then(|archive| archive.get_mut(&key.0))
        .and_then(|logs| logs.get_mut(&key.1))
    {
        let interrupted = matches!(label, State::Stopped | State::Failed { .. });
        output::end(log, interrupted);
    }
    let Some(job) = jobs.running.iter_mut().find(|job| job.id == key.0) else {
        return;
    };
    let Some(process) = job.commands.get_mut(&key.1) else {
        return;
    };
    process.cancel = None;
    let elapsed = process.started.elapsed();
    process.elapsed = Some(elapsed);
    let failed = !matches!(label, State::Exited { code: 0_i32, .. } | State::Stopped);
    process.outcome = label;
    let tracking = process.tracking.clone();
    let done = !job.commands.values().any(active);
    let file = job.file.clone();
    let early_failure = failed && !done && !job.stopped && job.foreground.is_none();
    if let Some(tracked) = &tracking {
        settle(registry, &mut jobs, tracked, outcome);
    }
    drop(jobs);
    if done {
        complete(registry, key.0).await;
    }
    if early_failure {
        let path = file.as_deref();
        let event = ("failure", String::new());
        deliver_alert(registry, key, path, event).await;
    }
}

async fn complete(registry: &Registry, id: u64) {
    let request = {
        let jobs = registry.shared.lock().await;
        let Some(job) = jobs.running.iter().find(|job| job.id == id) else {
            return;
        };
        let data = (!job.stopped && job.foreground.is_none())
            .then(|| (job.file.clone(), row(job, true), job.mode.clone()));
        drop(jobs);
        data
    };
    let result = if let Some((file, mut event, mode)) = request {
        let path = file.as_deref();
        summarize(registry, path, &mut event).await;
        let result = completion(path, &event, &mode).await;
        Some(result)
    } else {
        None
    };
    let mut jobs = registry.shared.lock().await;
    let Some(index) = jobs.running.iter().position(|job| job.id == id) else {
        return;
    };
    let mut job = jobs.running.remove(index);
    if let Some(reply) = job.foreground.take() {
        let delivery = reply.send(job);
        drop(delivery);
        jobs.ready.notify_waiters();
        return;
    }
    let mut notice = None;
    if !job.stopped
        && let Some(delivery) = result
    {
        let owner = job.owner.clone();
        let inbox = jobs.inboxes.entry(owner).or_default();
        match delivery {
            Ok(delivery) => {
                if let Some(message) = delivery.model {
                    inbox.sequence += 1;
                    inbox.delivery.push_back(Report {
                        id,
                        sequence: inbox.sequence,
                        text: message,
                    });
                }
                notice.clone_from(&delivery.ui);
                if let Some(text) = delivery.ui {
                    let call = registry
                        .invocation
                        .as_ref()
                        .map(|source| source.call.clone());
                    inbox
                        .notifications
                        .push_back((id, Ok(Notice { call, text })));
                }
            }
            Err(error) => inbox.notifications.push_back((id, Err(error))),
        }
    }
    let outcome = job
        .commands
        .iter()
        .map(|(&slot, command)| command_outcome(slot, &command.outcome))
        .collect::<Vec<_>>()
        .join("; ");
    events::emit(
        &registry.events,
        &Event::JobEnd {
            id,
            notice,
            outcome,
        },
    );
    if !job.stopped {
        jobs.completed.push_front(job);
        jobs.completed.truncate(RETAIN);
    }
    jobs.ready.notify_waiters();
    drop(jobs);
    registry.changes.send_modify(|revision| *revision += 1);
}

fn completion_failure(error: &Error) -> String {
    format!("job-complete: {error}")
}

pub async fn take_worker_failures(registry: &Registry) -> Vec<String> {
    let mut jobs = registry.shared.lock().await;
    let mut failures = Vec::new();
    let Some(inbox) = jobs.inboxes.get_mut(&registry.owner) else {
        return failures;
    };
    for (_, notice) in inbox.notifications.drain(..) {
        if let Err(error) = notice {
            let reason = completion_failure(&error);
            failures.push(reason);
        }
    }
    drop(jobs);
    failures
}

pub async fn wait_for_delivery(registry: &Registry) {
    loop {
        let ready = {
            let jobs = registry.shared.lock().await;
            let pending = jobs.inboxes.get(&registry.owner).is_some_and(|inbox| {
                inbox
                    .notifications
                    .iter()
                    .any(|entry| matches!(entry, (_, Err(_))))
                    || !inbox.delivery.is_empty()
            });
            if pending
                || !jobs
                    .running
                    .iter()
                    .any(|job| visible(registry, job) && job.requires_delivery)
            {
                return;
            }
            Arc::clone(&jobs.ready).notified_owned()
        };
        ready.await;
    }
}

pub async fn next_notice(registry: &Registry) -> Notice {
    loop {
        let ready = {
            let mut jobs = registry.shared.lock().await;
            if let Some(inbox) = jobs.inboxes.get_mut(&registry.owner)
                && let Some((_, notice)) = inbox.notifications.pop_front()
            {
                return match notice {
                    Ok(message) => message,
                    Err(error) => Notice {
                        call: None,
                        text: completion_failure(&error),
                    },
                };
            }
            Arc::clone(&jobs.ready).notified_owned()
        };
        ready.await;
    }
}

fn ready(inbox: &Inbox) -> bool {
    inbox
        .delivery
        .back()
        .is_some_and(|report| report.sequence > inbox.attempted)
}

pub async fn wake(registry: &Registry) -> bool {
    let jobs = registry.shared.lock().await;
    jobs.inboxes.get(&registry.owner).is_some_and(ready)
}

pub async fn wait_for_wake(registry: &Registry) {
    loop {
        let pending = {
            let jobs = registry.shared.lock().await;
            if jobs.inboxes.get(&registry.owner).is_some_and(ready) {
                return;
            }
            Arc::clone(&jobs.ready).notified_owned()
        };
        pending.await;
    }
}

pub async fn busy(registry: &Registry) -> bool {
    let jobs = registry.shared.lock().await;
    !jobs.running.is_empty() || jobs.inboxes.values().any(ready)
}

pub async fn pending(registry: &Registry) -> Option<(u64, String)> {
    let jobs = registry.shared.lock().await;
    let inbox = jobs.inboxes.get(&registry.owner)?;
    let result = report(inbox);
    drop(jobs);
    result
}

pub async fn for_request(registry: &Registry) -> Option<(u64, String)> {
    let mut jobs = registry.shared.lock().await;
    let inbox = jobs.inboxes.get_mut(&registry.owner)?;
    let pending = report(inbox)?;
    inbox.attempted = pending.0;
    drop(jobs);
    Some(pending)
}

fn report(inbox: &Inbox) -> Option<(u64, String)> {
    let through = inbox.delivery.back()?.sequence;
    let report = inbox
        .delivery
        .iter()
        .map(|report| report.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    Some((through, report))
}

pub async fn acknowledge(registry: &Registry, through: u64) {
    let mut jobs = registry.shared.lock().await;
    if let Some(inbox) = jobs.inboxes.get_mut(&registry.owner) {
        inbox.delivery.retain(|report| report.sequence > through);
    }
}

pub async fn snapshot(registry: &Registry) -> Snapshot<'_> {
    let jobs = registry.shared.lock().await;
    Snapshot { jobs, registry }
}

#[must_use]
pub fn operations(snapshot: &Snapshot<'_>) -> Arc<Calls> {
    let owner = &snapshot.registry.owner;
    match snapshot.jobs.operations.get(owner) {
        Some(calls) => Arc::clone(calls),
        None => Arc::default(),
    }
}

#[must_use]
pub fn counts(snapshot: &Snapshot<'_>) -> (usize, usize) {
    let total = snapshot.jobs.running.len();
    let workers = snapshot
        .jobs
        .running
        .iter()
        .filter(|job| matches!(job.owner, Owner::Worker(_)))
        .count();
    (total - workers, workers)
}

pub async fn running(registry: &Registry) -> usize {
    registry
        .shared
        .lock()
        .await
        .running
        .iter()
        .filter(|job| job.owner == registry.owner)
        .count()
}

pub async fn running_ids(registry: &Registry) -> Vec<u64> {
    registry
        .shared
        .lock()
        .await
        .running
        .iter()
        .filter(|job| visible(registry, job))
        .map(|job| job.id)
        .collect()
}

fn visible(registry: &Registry, job: &Job) -> bool {
    registry.owner == job.owner
}

pub async fn release(registry: &Registry) -> Result<(), ShutdownError> {
    shutdown(registry).await?;
    let mut jobs = registry.shared.lock().await;
    jobs.completed.retain(|job| !visible(registry, job));
    jobs.archives.remove(&registry.owner);
    jobs.operations.remove(&registry.owner);
    let previous = jobs.inboxes.remove(&registry.owner);
    drop(jobs);
    if let Some(inbox) = previous {
        for (_, notice) in inbox.notifications {
            if let Err(error) = notice {
                let reason = completion_failure(&error);
                let failure = ShutdownError::Delivery(reason);
                return Err(failure);
            }
        }
    }
    Ok(())
}

fn remove_completed(registry: &Registry, jobs: &mut Jobs, id: u64) -> Value {
    let Some(index) = jobs
        .completed
        .iter()
        .position(|job| job.id == id && visible(registry, job))
    else {
        return json!({"missing":id});
    };
    jobs.completed.remove(index);
    if let Some(inbox) = jobs.inboxes.get_mut(&registry.owner) {
        inbox.delivery.retain(|report| report.id != id);
        inbox.notifications.retain(|(source, _)| *source != id);
    }
    json!({"stopped":id})
}

fn cancel(job: &mut Job) {
    job.stopped = true;
    for process in job.commands.values_mut() {
        process.cancel = None;
    }
}

pub async fn stop_running(registry: &Registry, id: u64) -> bool {
    let mut jobs = registry.shared.lock().await;
    let target = jobs.running.iter_mut().find(|job| {
        job.id == id
            && visible(registry, job)
            && job.foreground.is_none()
            && job.commands.values().any(active)
    });
    let Some(job) = target else { return false };
    cancel(job);
    drop(jobs);
    true
}

pub async fn stop_all(registry: &Registry) {
    let mut jobs = registry.shared.lock().await;
    for job in &mut jobs.running {
        if visible(registry, job) {
            cancel(job);
        }
    }
}

pub async fn shutdown(registry: &Registry) -> Result<(), ShutdownError> {
    stop_all(registry).await;
    let deadline = std::time::Duration::from_secs(2);
    let wait = wait_for_idle(registry, None);
    if let Err(error) = tokio::time::timeout(deadline, wait).await {
        tracing::error!(%error);
        return Err(ShutdownError::Timeout);
    }
    Ok(())
}

fn command_outcome(index: usize, state: &State) -> String {
    let label = match state {
        State::Exited { code, .. } => format!("exit status: {code}"),
        State::Failed { .. } => String::from("failed"),
        State::LaunchFailed { .. } => String::from("launch failed"),
        State::Stopped => String::from("stopped"),
        State::Interrupted { signal } => format!("interrupted: {signal}"),
        State::Running => String::from("running"),
    };
    format!("Command {}: {label}", index + 1)
}

fn failures(job: &Job) -> Vec<String> {
    job.commands
        .iter()
        .filter(|(_, process)| {
            !active(process) && !matches!(process.outcome, State::Exited { code: 0_i32, .. })
        })
        .map(|(&index, process)| command_outcome(index, &process.outcome))
        .collect()
}

async fn wait_for_idle(registry: &Registry, target: Option<u64>) {
    loop {
        let ready = {
            let jobs = registry.shared.lock().await;
            if !jobs
                .running
                .iter()
                .any(|job| visible(registry, job) && target.is_none_or(|id| job.id == id))
            {
                return;
            }
            Arc::clone(&jobs.ready).notified_owned()
        };
        ready.await;
    }
}

pub async fn dispatch(registry: &Registry, file: Option<&Path>, route: &str, args: &str) -> String {
    match workflow(registry, file, route, args, |_, _| async { Ok(None) }).await {
        Ok(message) => message,
        Err(error) => error.to_string(),
    }
}

pub async fn workflow<P, F>(
    registry: &Registry,
    file: Option<&Path>,
    route: &str,
    args: &str,
    prepare: P,
) -> Result<String, Error>
where
    P: Fn(String, lifecycle::Approved) -> F + Send + Sync,
    F: Future<Output = Result<Option<Task>, String>> + Send,
{
    let arguments = if args.starts_with('{') || args.starts_with('[') {
        serde_json::from_str(args)?
    } else if let Ok(number) = args.parse::<u64>() {
        Value::from(number)
    } else {
        let raw = args.to_owned();
        Value::String(raw)
    };
    if arguments.get("commands").is_some() {
        serde_json::from_str::<BatchFields>(args)?;
    }
    let request = Policy::JobCommand {
        route: route.to_owned(),
        arguments,
    };
    let action = policy(file, request).await?;
    if let Action::Notice { text } = action {
        return Ok(text);
    }
    let event = apply(registry, file, action, prepare).await?;
    let feedback = Policy::JobFeedback(event);
    policy(file, feedback).await
}

pub async fn listing(registry: &Registry, include_completed: bool) -> Value {
    let jobs = registry.shared.lock().await;
    let rows = jobs
        .running
        .iter()
        .chain(&jobs.completed)
        .filter(|job| {
            visible(registry, job)
                && job.foreground.is_none()
                && (include_completed || job.commands.values().any(active))
        })
        .map(|job| row(job, false))
        .collect::<Vec<_>>();
    drop(jobs);
    json!({"rows":rows,"include_completed":include_completed})
}

async fn apply<P, F>(
    registry: &Registry,
    file: Option<&Path>,
    action: Action,
    prepare: P,
) -> Result<Value, Error>
where
    P: Fn(String, lifecycle::Approved) -> F + Send + Sync,
    F: Future<Output = Result<Option<Task>, String>> + Send,
{
    let event = match action {
        Action::Snapshot { include_completed } => listing(registry, include_completed).await,
        Action::Input(request) => {
            let response = send_input(registry, file, request);
            Box::pin(response).await?
        }
        Action::Inspect { id } => {
            let mut jobs = registry.shared.lock().await;
            let Jobs {
                running, completed, ..
            } = &mut *jobs;
            let Some(job) = running
                .iter_mut()
                .chain(completed)
                .find(|job| job.id == id && visible(registry, job))
            else {
                let missing = json!({"missing":id});
                return Ok(missing);
            };
            for process in job.commands.values_mut() {
                if let Some(pipe) = &mut process.input
                    && let Some(prompt) = &mut pipe.prompt
                {
                    prompt.inspected = true;
                }
            }
            let mut entry = row(job, true);
            drop(jobs);
            summarize(registry, file, &mut entry).await;
            json!({"status":entry})
        }
        Action::Cancel { id } => {
            let mut jobs = registry.shared.lock().await;
            let Some(job) = jobs
                .running
                .iter_mut()
                .find(|job| job.id == id && visible(registry, job))
            else {
                let event = remove_completed(registry, &mut jobs, id);
                return Ok(event);
            };
            if job.stopped {
                return Ok(json!({"stopping":id}));
            }
            cancel(job);
            drop(jobs);
            let target = Some(id);
            wait_for_idle(registry, target).await;
            json!({"stopped":id})
        }
        Action::Launch(spec) => {
            let check = preflight(prepare, registry, file, spec.request.commands);
            let batch = Box::pin(check).await?;
            let mode = spec.mode.clone();
            let request = Policy::Delivery(mode);
            let delivery = policy(file, request).await?;
            let timeout = shell::command_timeout(file, spec.request.timeout).await?;
            let mut jobs = registry.shared.lock().await;
            let launch = Approved {
                batch,
                mode: spec.mode,
                interval_ms: spec.interval_ms,
                requires_delivery: delivery,
                timeout,
            };
            start_batch(registry, &mut jobs, file, launch)
        }
        Action::Notice { text } => json!({"notice":text}),
    };
    Ok(event)
}

fn start_batch(
    registry: &Registry,
    jobs: &mut Jobs,
    file: Option<&Path>,
    Approved {
        batch,
        mode,
        interval_ms,
        requires_delivery,
        timeout,
    }: Approved,
) -> Value {
    if batch.commands.is_empty() {
        return json!({"empty":true});
    }
    if batch
        .commands
        .values()
        .any(|spec| matches!(spec, Prepared::Shell(command) if command.command.trim().is_empty() || command.command.len() > TAIL))
    {
        return json!({"bytes":TAIL});
    }
    jobs.next += 1;
    let id = jobs.next;
    let owner = registry.owner.clone();
    let logs = batch
        .commands
        .keys()
        .map(|index| (*index, output::Log::default()))
        .collect();
    jobs.archives.entry(owner).or_default().insert(id, logs);
    let commands = batch
        .commands
        .into_iter()
        .map(|(index, spec)| {
            let process = start(registry, jobs, (id, index), spec, timeout, interval_ms);
            (index, process)
        })
        .collect();
    let job = Job {
        file: file.map(Path::to_owned),
        id,
        mode,
        requires_delivery,
        owner: registry.owner.clone(),
        foreground: None,
        stopped: false,
        commands,
    };
    let entry = row(&job, true);
    let failed = !job.commands.values().any(active);
    jobs.running.push(job);
    if failed {
        let registry = Arc::clone(registry);
        let task = tokio::spawn(async move {
            complete(&registry, id).await;
        });
        drop(task);
    }
    let rejected = batch.rejected.into_values().collect::<Vec<_>>();
    json!({"launch":entry,"rejected":rejected})
}

fn tracking(registry: &Registry, index: usize) -> Option<Tracking> {
    registry.invocation.clone().map(|invocation| Tracking {
        index,
        invocation,
        owner: registry.owner.clone(),
    })
}

fn start(
    registry: &Registry,
    jobs: &mut Jobs,
    key: (u64, usize),
    spec: Prepared,
    timeout: u64,
    interval_ms: u64,
) -> Process {
    let tracking = tracking(registry, key.1);
    let started_at = std::time::Instant::now();
    let running = operation::start();
    let (cancel, stopped) = oneshot::channel();
    let (spec, launch) = match spec {
        Prepared::Shell(command) => {
            let result = background(registry, key, &command, timeout, stopped);
            (command, result)
        }
        Prepared::Tool(tool, task) => {
            let label = ShellSpec {
                search: None,
                command: tool,
                interactive: false,
                cwd: None,
                ready: None,
                alert: None,
            };
            background_tool(registry, key, task, timeout, stopped);
            (label, Ok(None))
        }
    };
    let (cancel, input, outcome, operation) = match launch {
        Ok(input) => {
            let started = Event::JobStart {
                command: spec.command.clone(),
                id: key.0,
            };
            events::emit(&registry.events, &started);
            (Some(cancel), input, State::Running, running)
        }
        Err(error) => {
            let reason = error.to_string();
            let detail = reason.clone();
            let failure = Outcome::LaunchFailed(detail);
            (
                None,
                None,
                State::LaunchFailed { reason },
                operation::settle(running, failure),
            )
        }
    };
    if let Some(tracked) = &tracking {
        track(registry, jobs, tracked, operation);
    }
    let elapsed = matches!(outcome, State::LaunchFailed { .. }).then(|| started_at.elapsed());
    Process {
        watch: alerts::watch(interval_ms),
        started: started_at,
        elapsed,
        cancel,
        input,
        spec,
        outcome,
        tail: VecDeque::new(),
        tracking,
    }
}

async fn deliver_alert(
    registry: &Registry,
    (id, index): (u64, usize),
    file: Option<&Path>,
    (kind, line): (&str, String),
) {
    let reference = format!("job://{id}/{}", index + 1);
    let request = Policy::Alert {
        kind: kind.to_owned(),
        reference,
        line,
    };
    let result = policy::<String>(file, request).await;
    let mut jobs = registry.shared.lock().await;
    if !jobs
        .running
        .iter()
        .any(|job| job.id == id && !job.stopped && job.commands.values().any(active))
    {
        return;
    }
    let owner = registry.owner.clone();
    let inbox = jobs.inboxes.entry(owner).or_default();
    let notice = result.map(|text| {
        inbox.sequence += 1;
        inbox.delivery.push_back(Report {
            id,
            sequence: inbox.sequence,
            text: text.clone(),
        });
        Notice { call: None, text }
    });
    inbox.notifications.push_back((id, notice));
    jobs.ready.notify_waiters();
}

async fn launch_foreground(
    registry: &Registry,
    command: String,
    search: Option<crate::search::Command>,
    timeout: u64,
) -> (u64, oneshot::Receiver<Job>) {
    let mut jobs = registry.shared.lock().await;
    jobs.next += 1;
    let id = jobs.next;
    let spec = Prepared::Shell(ShellSpec {
        command,
        interactive: false,
        search,
        cwd: None,
        ready: None,
        alert: None,
    });
    let process = start(registry, &mut jobs, (id, 0), spec, timeout, 0);
    let failed = !active(&process);
    let (reply, receiver) = oneshot::channel();
    let owner = registry.owner.clone();
    let log = output::Log::default();
    let logs = BTreeMap::from([(0, log)]);
    jobs.archives.entry(owner).or_default().insert(id, logs);
    jobs.running.push(Job {
        id,
        owner: registry.owner.clone(),
        commands: BTreeMap::from([(0, process)]),
        file: None,
        mode: String::new(),
        foreground: Some(reply),
        requires_delivery: false,
        stopped: false,
    });
    drop(jobs);
    if failed {
        complete(registry, id).await;
    }
    (id, receiver)
}

pub async fn run(
    registry: &Registry,
    file: Option<&Path>,
    raw: &str,
) -> Result<(String, bool), Error> {
    let call = lifecycle::Tool {
        identity: identity(registry, None),
        arguments: raw,
        cwd: workspace(registry),
        name: "bash",
    };
    let checked = lifecycle::check(&registry.reserve, file, call, &[])
        .await
        .map_err(Error::Denied)?;
    run_checked(registry, file, checked).await
}

pub async fn run_checked(
    registry: &Registry,
    file: Option<&Path>,
    checked: lifecycle::Checked<'_>,
) -> Result<(String, bool), Error> {
    let job = foreground(registry, file, checked).await?;
    let success = job
        .commands
        .values()
        .all(|process| matches!(process.outcome, State::Exited { code: 0_i32, .. }));
    let mut event = row(&job, true);
    summarize(registry, file, &mut event).await;
    let request = Policy::ShellResult(event);
    let text = policy(file, request).await?;
    Ok((text, success))
}

async fn foreground(
    registry: &Registry,
    file: Option<&Path>,
    checked: lifecycle::Checked<'_>,
) -> Result<Job, Error> {
    let raw = lifecycle::arguments(&checked);
    let args: shell::Shell = serde_json::from_str(raw)?;
    let timeout = shell::command_timeout(file, args.timeout).await?;
    wait_foreground(registry, args.command, None, timeout).await
}

async fn wait_foreground(
    registry: &Registry,
    command: String,
    search: Option<crate::search::Command>,
    timeout: u64,
) -> Result<Job, Error> {
    let (id, receiver) = launch_foreground(registry, command, search, timeout).await;
    let owner = Arc::clone(registry);
    let guard = scopeguard::guard(id, move |key| {
        let task = tokio::spawn(async move {
            let mut jobs = owner.shared.lock().await;
            if let Some(job) = jobs.running.iter_mut().find(|job| job.id == key) {
                cancel(job);
            }
        });
        drop(task);
    });
    let job = receiver.await?;
    scopeguard::ScopeGuard::into_inner(guard);
    Ok(job)
}

pub async fn shell_result(
    registry: &Registry,
    file: Option<&Path>,
    checked: lifecycle::Checked<'_>,
) -> Result<Value, Error> {
    let job = foreground(registry, file, checked).await?;
    let (code, text, truncated, path, elapsed) = foreground_output(registry, &job).await?;
    Ok(json!({
        "output": text,
        "truncated": truncated,
        "exit_code": code,
        "wall_time_seconds": elapsed.as_secs_f64(),
        "full_output_path": path,
    }))
}

pub async fn search(
    registry: &Registry,
    file: Option<&Path>,
    checked: lifecycle::Checked<'_>,
    kind: crate::search::Kind,
) -> Result<Value, Error> {
    let identity = lifecycle::identity(&checked);
    let command = crate::search::prepare(kind, checked).await?;
    let label = crate::search::label(&command);
    let raw = json!({"command": label}).to_string();
    let call = lifecycle::Tool {
        identity,
        arguments: &raw,
        cwd: workspace(registry),
        name: "bash",
    };
    lifecycle::check(&registry.reserve, file, call, &[])
        .await
        .map_err(Error::Denied)?;
    let timeout = shell::command_timeout(file, None).await?;
    let search = Some(command);
    let job = wait_foreground(registry, label, search, timeout).await?;
    let (code, text, truncated, path, _) = foreground_output(registry, &job).await?;
    crate::search::result(kind, code, &text, truncated, &path).map_err(Error::Search)
}

async fn foreground_output(
    registry: &Registry,
    job: &Job,
) -> Result<(i32, String, bool, String, std::time::Duration), Error> {
    let path = format!("job://{}/1", job.id);
    let process = job.commands.get(&0).ok_or(output::Error::Missing)?;
    let code = match &process.outcome {
        State::Exited { code, .. } => *code,
        State::Failed { reason } | State::LaunchFailed { reason } => {
            return Err(Error::Foreground {
                path,
                reason: reason.clone(),
            });
        }
        State::Interrupted { signal } => {
            let reason = format!("Command interrupted by {signal}");
            return Err(Error::Foreground { path, reason });
        }
        State::Stopped => {
            let error = Error::Shell(shell::Error::Cancelled);
            return Err(error);
        }
        State::Running => {
            let error = Error::Shell(shell::Error::Process);
            return Err(error);
        }
    };
    let elapsed = process.elapsed.ok_or(shell::Error::Process)?;
    let source = log(registry, &path).await?;
    let (text, truncated) = output::prefix(source).await?;
    Ok((code, text, truncated, path, elapsed))
}

pub async fn retain_output(registry: &Registry, bytes: &[u8]) -> Result<String, output::Error> {
    let (file, mut writer) = output::spool().await?;
    writer.write_all(bytes).await?;
    writer.flush().await?;
    let mut log = output::Log::default();
    output::publish(&mut log, &file, bytes);
    output::end(&mut log, false);
    let logs = BTreeMap::from([(0, log)]);
    let owner = registry.owner.clone();
    let mut jobs = registry.shared.lock().await;
    jobs.next += 1;
    let id = jobs.next;
    jobs.archives.entry(owner).or_default().insert(id, logs);
    drop(jobs);
    let path = format!("job://{id}/1");
    Ok(path)
}

pub async fn logs(
    registry: &Registry,
    path: &str,
) -> Result<Vec<(String, output::Log)>, output::Error> {
    let (id, command) = output::reference(path)?;
    let jobs = registry.shared.lock().await;
    let logs = jobs
        .archives
        .get(&registry.owner)
        .and_then(|archive| archive.get(&id))
        .ok_or(output::Error::Missing)?;
    let selected = logs
        .iter()
        .filter(|(index, _)| command.is_none_or(|value| value == **index))
        .map(|(index, log)| (format!("job://{id}/{}", index + 1), log.clone()))
        .collect::<Vec<_>>();
    drop(jobs);
    if selected.is_empty() {
        return Err(output::Error::Missing);
    }
    Ok(selected)
}

pub async fn log(registry: &Registry, path: &str) -> Result<output::Log, output::Error> {
    let mut selected = logs(registry, path).await?;
    if selected.len() != 1 {
        return Err(output::Error::Missing);
    }
    let (_, log) = selected.pop().ok_or(output::Error::Missing)?;
    Ok(log)
}
async fn report_output(
    registry: &Registry,
    file: Option<&Path>,
    path: &str,
) -> Result<String, Error> {
    let source = log(registry, path).await?;
    let rules = policy(file, Policy::SummaryRules).await?;
    let sample = crate::command_sample::sample(source, rules).await?;
    let data = serde_json::from_str(&sample)?;
    let request = Policy::Summary(data);
    policy(file, request).await
}
async fn summarize(
    registry: &Registry,
    file: Option<&std::path::Path>,
    event: &mut serde_json::Value,
) {
    let Some(commands) = event
        .get_mut("commands")
        .and_then(serde_json::Value::as_array_mut)
    else {
        return;
    };
    for item in commands {
        let Some(path) = item.get("ref").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let summary = report_output(registry, file, path).await;
        if let Some(fields) = item.as_object_mut() {
            let value = match summary {
                Ok(text) => text,
                Err(reason) => format!("[summary unavailable: {reason}]"),
            };
            let field = "summary".to_owned();
            let content = serde_json::Value::String(value);
            fields.insert(field, content);
        }
    }
}
