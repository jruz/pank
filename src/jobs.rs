//! A per-Pank registry, shared by the UI and all tool rounds, never serialized.
use crate::{
    events::{self, Emitter, Event},
    hooks,
    modules::Extension,
    operation::{self, Calls, Change, Operation, Outcome},
    shell,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};
use tokio::{
    io::AsyncReadExt as _,
    sync::{Mutex, Notify, oneshot, watch},
};

const RETAIN: usize = 32;
const TAIL: usize = 4096;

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
    events: Emitter,
    invocation: Option<Invocation>,
    owner: Owner,
    shared: Arc<Mutex<Jobs>>,
}

#[derive(Default)]
pub enum DeliveryMode {
    Handoff,
    #[default]
    Open,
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
    mode: DeliveryMode,
    notifications: VecDeque<(u64, Result<Notice, Error>)>,
    sequence: u64,
}

pub struct Snapshot<'registry> {
    jobs: tokio::sync::MutexGuard<'registry, Jobs>,
    registry: &'registry Registry,
}

#[derive(Default)]
struct Jobs {
    completed: VecDeque<Job>,
    inboxes: BTreeMap<Owner, Inbox>,
    next: u64,
    operations: BTreeMap<Owner, Arc<Calls>>,
    ready: Arc<Notify>,
    running: Vec<Job>,
}

struct Job {
    commands: Vec<Process>,
    file: Option<PathBuf>,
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
    outcome: State,
    spec: Command,
    tail: VecDeque<u8>,
    tracking: Option<Tracking>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    command: String,
    cwd: Option<PathBuf>,
}

#[derive(serde::Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Cancel { id: u64 },
    Inspect { id: u64 },
    Launch(Launch),
    Notice { text: String },
    Snapshot { include_completed: bool },
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Launch {
    mode: String,
    request: Request,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    commands: Vec<Command>,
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
    #[error("agent.scm: {0}")]
    Json(#[from] serde_json::Error),
    #[error("agent.scm: {0}")]
    Policy(&'static str),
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
        events,
        invocation: None,
        owner: Owner::Worker(id),
        shared: Arc::clone(&parent.shared),
    };
    Arc::new(scope)
}

#[must_use]
pub fn main(jobs: &Registry, events: Emitter) -> Registry {
    let scope = Scope {
        changes: jobs.changes.clone(),
        cwd: None,
        events,
        invocation: None,
        owner: Owner::Main,
        shared: Arc::clone(&jobs.shared),
    };
    Arc::new(scope)
}

#[must_use]
pub fn invocation(registry: &Registry, call: &str, tool: &str) -> Registry {
    let source = Invocation {
        call: call.to_owned(),
        tool: tool.to_owned(),
    };
    let scope = Scope {
        changes: registry.changes.clone(),
        cwd: registry.cwd.clone(),
        events: registry.events.clone(),
        invocation: Some(source),
        owner: registry.owner.clone(),
        shared: Arc::clone(&registry.shared),
    };
    Arc::new(scope)
}

#[must_use]
pub fn workspace(registry: &Registry) -> Option<&Path> {
    registry.cwd.as_deref()
}

#[must_use]
pub fn subscribe(registry: &Registry) -> watch::Receiver<usize> {
    registry.changes.subscribe()
}

#[must_use]
pub fn emitter(registry: &Registry) -> &Emitter {
    &registry.events
}

async fn policy(
    file: Option<&Path>,
    function: &'static str,
    args: &[&str],
) -> Result<String, Error> {
    let missing = Error::Policy(function);
    hooks::policy(file, Extension::Agent, function, args)
        .await
        .map_err(Error::Policy)?
        .ok_or(missing)
}

fn active(process: &Process) -> bool {
    matches!(process.outcome, State::Running)
}

fn row(job: &Job, output: bool) -> Value {
    let rows = job
        .commands
        .iter()
        .map(|process| {
            let tail = output.then(|| {
                let bytes = process.tail.iter().copied().collect::<Vec<_>>();
                let text = String::from_utf8_lossy(&bytes);
                crate::capabilities::json::last_chars(&text, TAIL)
            });
            json!({"state":process.outcome,"command":process.spec.command,"output":tail})
        })
        .collect::<Vec<_>>();
    let active = job.commands.iter().any(active);
    json!({"id": job.id, "commands":rows, "active":active})
}

async fn append(registry: &Registry, key: (u64, usize), bytes: &[u8]) {
    let mut jobs = registry.shared.lock().await;
    if let Some(job) = jobs.running.iter_mut().find(|job| job.id == key.0)
        && let Some(process) = job.commands.get_mut(key.1)
    {
        process.tail.extend(bytes);
        let excess = process.tail.len().saturating_sub(TAIL * 4);
        process.tail.drain(..excess);
    }
}

async fn drain_tail(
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
            append(registry, key, chunk).await;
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

fn background(
    registry: &Registry,
    key: (u64, usize),
    spec: &Command,
    timeout: u64,
    stopped: oneshot::Receiver<()>,
) -> Result<(), shell::Error> {
    let start = std::time::Instant::now();
    let cwd = match (workspace(registry), spec.cwd.as_deref()) {
        (Some(base), Some(directory)) => {
            let resolved = base.join(directory);
            Some(resolved)
        }
        (base, directory) => directory.or(base).map(Path::to_owned),
    };
    let directory = cwd.as_deref();
    let child = shell::launch_in(&spec.command, directory)?;
    let registry = Arc::clone(registry);
    let worker = tokio::spawn(async move {
        let result = shell::supervise(child, stopped, timeout, async |stdout, stderr| {
            tokio::try_join!(
                drain_tail(stdout, &registry, key),
                drain_tail(stderr, &registry, key)
            )?;
            Ok(())
        })
        .await;
        let (label, outcome) = match result {
            Ok(((), status)) => {
                let outcome = if status.success() {
                    Outcome::Success
                } else {
                    Outcome::Error
                };
                (exited(status, start.elapsed()), outcome)
            }
            Err(shell::Error::Cancelled) => (State::Stopped, Outcome::Error),
            Err(error) => (
                State::Failed {
                    reason: error.to_string(),
                },
                Outcome::Error,
            ),
        };
        finish(&registry, key, label, outcome).await;
    });
    drop(worker);
    Ok(())
}

async fn completion(file: Option<&Path>, event: &Value, mode: &str) -> Result<Delivery, Error> {
    let data = event.to_string();
    let response = policy(file, "job-complete", &[&data, mode]).await?;
    let delivery = serde_json::from_str(&response)?;
    Ok(delivery)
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
        .copied();
    if let Some(operation) = running {
        let settled = operation::settle(operation, outcome);
        track(registry, jobs, tracking, settled);
    }
}

async fn finish(registry: &Registry, key: (u64, usize), label: State, outcome: Outcome) {
    let mut jobs = registry.shared.lock().await;
    let Some(job) = jobs.running.iter_mut().find(|job| job.id == key.0) else {
        return;
    };
    let Some(process) = job.commands.get_mut(key.1) else {
        return;
    };
    process.cancel = None;
    process.outcome = label;
    let tracking = process.tracking.clone();
    let done = !job.commands.iter().any(active);
    if let Some(tracked) = &tracking {
        settle(registry, &mut jobs, tracked, outcome);
    }
    drop(jobs);
    if done {
        complete(registry, key.0).await;
    }
}

async fn complete(registry: &Registry, id: u64) {
    let request = {
        let jobs = registry.shared.lock().await;
        let Some(job) = jobs.running.iter().find(|job| job.id == id) else {
            return;
        };
        let data = (!job.stopped).then(|| (job.file.clone(), row(job, true), job.mode.clone()));
        drop(jobs);
        data
    };
    let result = if let Some((file, event, mode)) = request {
        Some(completion(file.as_deref(), &event, &mode).await)
    } else {
        None
    };
    let mut jobs = registry.shared.lock().await;
    let Some(index) = jobs.running.iter().position(|job| job.id == id) else {
        return;
    };
    let job = jobs.running.remove(index);
    let mut notice = None;
    if !job.stopped
        && let Some(delivery) = result
    {
        let inbox = jobs.inboxes.entry(job.owner.clone()).or_default();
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
        .map(|command| match &command.outcome {
            State::Exited { code, .. } => format!("exit status: {code}"),
            State::Failed { reason } | State::LaunchFailed { reason } => reason.clone(),
            State::Stopped => "stopped".to_owned(),
            State::Interrupted { signal } => signal.clone(),
            State::Running => "running".to_owned(),
        })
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
                    .any(|(_, notice)| notice.is_err())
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
                && matches!(inbox.mode, DeliveryMode::Open)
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
    matches!(inbox.mode, DeliveryMode::Open)
        && inbox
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
    if matches!(inbox.mode, DeliveryMode::Handoff) {
        return None;
    }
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

pub async fn set_delivery(registry: &Registry, mode: DeliveryMode) {
    let mut jobs = registry.shared.lock().await;
    let owner = registry.owner.clone();
    let wake = matches!(mode, DeliveryMode::Open);
    jobs.inboxes.entry(owner).or_default().mode = mode;
    if wake {
        jobs.ready.notify_waiters();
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

fn forget(registry: &Registry, jobs: &mut Jobs, id: u64) -> Value {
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
    for process in &mut job.commands {
        process.cancel = None;
    }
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
    match workflow(registry, file, route, args).await {
        Ok(message) => message,
        Err(error) => error.to_string(),
    }
}

pub async fn workflow(
    registry: &Registry,
    file: Option<&Path>,
    route: &str,
    args: &str,
) -> Result<String, Error> {
    let raw = policy(file, "job-command", &[route, args]).await?;
    let action = serde_json::from_str(&raw)?;
    if let Action::Notice { text } = action {
        return Ok(text);
    }
    let event = apply(registry, file, action).await?;
    let data = event.to_string();
    policy(file, "job-feedback", &[&data]).await
}

async fn apply(registry: &Registry, file: Option<&Path>, action: Action) -> Result<Value, Error> {
    let event = match action {
        Action::Snapshot { include_completed } => {
            let jobs = registry.shared.lock().await;
            let rows = jobs
                .running
                .iter()
                .chain(&jobs.completed)
                .filter(|job| {
                    visible(registry, job) && (include_completed || job.commands.iter().any(active))
                })
                .map(|job| row(job, false))
                .collect::<Vec<_>>();
            drop(jobs);
            json!({"rows":rows,"include_completed":include_completed})
        }
        Action::Inspect { id } => {
            let jobs = registry.shared.lock().await;
            let Some(job) = jobs
                .running
                .iter()
                .chain(&jobs.completed)
                .filter(|job| visible(registry, job))
                .find(|job| job.id == id)
            else {
                let missing = json!({"missing":id});
                return Ok(missing);
            };
            let entry = row(job, true);
            drop(jobs);
            json!({"status":entry})
        }
        Action::Cancel { id } => {
            let mut jobs = registry.shared.lock().await;
            let Some(job) = jobs
                .running
                .iter_mut()
                .find(|job| job.id == id && visible(registry, job))
            else {
                return Ok(forget(registry, &mut jobs, id));
            };
            if job.stopped {
                return Ok(json!({"stopping":id}));
            }
            cancel(job);
            drop(jobs);
            wait_for_idle(registry, Some(id)).await;
            json!({"stopped":id})
        }
        Action::Launch(spec) => {
            let declared = policy(file, "job-requires-delivery", &[&spec.mode]).await?;
            let delivery = serde_json::from_str(&declared)?;
            let timeout = shell::command_timeout(file, spec.request.timeout).await?;
            let mut jobs = registry.shared.lock().await;
            launch(registry, &mut jobs, file, spec, delivery, timeout)
        }
        Action::Notice { text } => json!({"notice":text}),
    };
    Ok(event)
}

fn launch(
    registry: &Registry,
    jobs: &mut Jobs,
    file: Option<&Path>,
    Launch { mode, request }: Launch,
    requires_delivery: bool,
    timeout: u64,
) -> Value {
    if request.commands.is_empty() {
        return json!({"empty":true});
    }
    if request
        .commands
        .iter()
        .any(|spec| spec.command.trim().is_empty() || spec.command.len() > TAIL)
    {
        return json!({"bytes":TAIL});
    }
    jobs.next += 1;
    let id = jobs.next;
    let commands = request
        .commands
        .into_iter()
        .enumerate()
        .map(|(index, spec)| start(registry, jobs, (id, index), spec, timeout))
        .collect::<Vec<_>>();
    let job = Job {
        file: file.map(Path::to_owned),
        id,
        mode,
        requires_delivery,
        owner: registry.owner.clone(),
        stopped: false,
        commands,
    };
    let entry = row(&job, true);
    let failed = !job.commands.iter().any(active);
    jobs.running.push(job);
    if failed {
        let registry = Arc::clone(registry);
        drop(tokio::spawn(async move {
            complete(&registry, id).await;
        }));
    }
    json!({"launch":entry})
}

fn start(
    registry: &Registry,
    jobs: &mut Jobs,
    key: (u64, usize),
    spec: Command,
    timeout: u64,
) -> Process {
    let tracking = registry.invocation.clone().map(|invocation| Tracking {
        index: key.1,
        invocation,
        owner: registry.owner.clone(),
    });
    let running = operation::start();
    let (cancel, stopped) = oneshot::channel();
    let (cancel, outcome, operation) = match background(registry, key, &spec, timeout, stopped) {
        Ok(()) => {
            let started = Event::JobStart {
                command: spec.command.clone(),
                id: key.0,
            };
            events::emit(&registry.events, &started);
            (Some(cancel), State::Running, running)
        }
        Err(error) => (
            None,
            State::LaunchFailed {
                reason: error.to_string(),
            },
            operation::settle(running, Outcome::Error),
        ),
    };
    if let Some(tracked) = &tracking {
        track(registry, jobs, tracked, operation);
    }
    Process {
        cancel,
        spec,
        outcome,
        tail: VecDeque::new(),
        tracking,
    }
}
