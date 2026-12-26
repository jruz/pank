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

const LIMIT: usize = 8;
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
enum NotificationTarget {
    Inbox(Owner),
    Retired,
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

#[derive(Default)]
struct Inbox {
    delivery: VecDeque<(u64, String)>,
    mode: DeliveryMode,
    notifications: VecDeque<Result<Notice, Error>>,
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

struct Group {
    file: Option<PathBuf>,
    first: u64,
    mode: String,
    requires_delivery: bool,
    state: Mutex<String>,
}

struct Job {
    cancel: Option<oneshot::Sender<()>>,
    command: String,
    events: Emitter,
    group: Arc<Group>,
    id: u64,
    outcome: String,
    owner: Owner,
    tail: VecDeque<u8>,
    target: NotificationTarget,
    tracking: Option<Tracking>,
}

#[derive(serde::Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Cancel { id: u64 },
    Inspect { id: u64 },
    Launch(Launch),
    Notice { text: String },
    Snapshot,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Launch {
    commands: Vec<String>,
    mode: String,
    #[serde(default, deserialize_with = "shell::explicit_timeout")]
    timeout: Option<u64>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Delivery {
    model: Option<String>,
    state: String,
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
    let name = key.to_owned();
    let id = WorkerId(name);
    let scope = Scope {
        changes: parent.changes.clone(),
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
        events: registry.events.clone(),
        invocation: Some(source),
        owner: registry.owner.clone(),
        shared: Arc::clone(&registry.shared),
    };
    Arc::new(scope)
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

fn row(job: &Job) -> Value {
    json!([job.id, job.outcome, job.command])
}

pub async fn append(registry: &Registry, id: u64, bytes: &[u8]) {
    let mut jobs = registry.shared.lock().await;
    if let Some(job) = jobs.running.iter_mut().find(|job| job.id == id) {
        job.tail.extend(bytes);
        let excess = job.tail.len().saturating_sub(TAIL);
        job.tail.drain(..excess);
    }
}

async fn drain_tail(
    mut reader: impl tokio::io::AsyncRead + Unpin,
    registry: &Registry,
    id: u64,
) -> std::io::Result<()> {
    let mut bytes = [0_u8; 4096];
    loop {
        let size = reader.read(&mut bytes).await?;
        if size == 0 {
            break;
        }
        if let Some(chunk) = bytes.get(..size) {
            append(registry, id, chunk).await;
        }
    }
    Ok(())
}

fn background_failure(error: &shell::Error) -> String {
    if matches!(error, shell::Error::Cancelled) {
        return "stopped".to_owned();
    }
    if matches!(error, shell::Error::Timeout(_)) {
        return error.to_string();
    }
    format!("failed: {error}")
}

fn background(
    registry: &Registry,
    id: u64,
    script: &str,
    timeout: u64,
    stopped: oneshot::Receiver<()>,
) -> Result<(), shell::Error> {
    let child = shell::launch(script)?;
    let registry = Arc::clone(registry);
    let worker = tokio::spawn(async move {
        let result = shell::supervise(child, stopped, timeout, async |stdout, stderr| {
            tokio::try_join!(
                drain_tail(stdout, &registry, id),
                drain_tail(stderr, &registry, id)
            )?;
            Ok(())
        })
        .await;
        let (label, outcome) = match result {
            Ok(((), status)) if status.success() => (status.to_string(), Outcome::Success),
            Ok(((), status)) => (status.to_string(), Outcome::Error),
            Err(error) => (background_failure(&error), Outcome::Error),
        };
        finish(&registry, id, label, outcome).await;
    });
    drop(worker);
    Ok(())
}

async fn completion(
    group: &Group,
    id: u64,
    outcome: &str,
    remaining: usize,
    state: &str,
) -> Result<Delivery, Error> {
    let args: [&str; 6] = [
        &id.to_string(),
        outcome,
        &group.first.to_string(),
        &group.mode,
        &remaining.to_string(),
        state,
    ];
    let file = group.file.as_deref();
    let response = policy(file, "job-complete", &args).await?;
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

pub async fn finish(registry: &Registry, id: u64, label: String, outcome: Outcome) {
    let group = {
        let jobs = registry.shared.lock().await;
        let Some(job) = jobs.running.iter().find(|job| job.id == id) else {
            return;
        };
        let shared = Arc::clone(&job.group);
        drop(jobs);
        shared
    };
    let mut state = group.state.lock().await;
    let remaining = registry
        .shared
        .lock()
        .await
        .running
        .iter()
        .filter(|job| job.id != id && Arc::ptr_eq(&job.group, &group))
        .count();
    let result = completion(&group, id, &label, remaining, &state).await;
    let mut jobs = registry.shared.lock().await;
    let Some(index) = jobs.running.iter().position(|job| job.id == id) else {
        return;
    };
    let mut job = jobs.running.remove(index);
    job.cancel = None;
    job.outcome = label;
    let notice = match &result {
        Ok(delivery) => delivery.ui.clone(),
        Err(error) => {
            tracing::debug!(%error);
            None
        }
    };
    let finished = Event::JobEnd {
        id,
        notice,
        outcome: job.outcome.clone(),
    };
    events::emit(&job.events, &finished);
    let target = job.target.clone();
    let tracking = job.tracking.clone();
    if let Some(tracked) = &tracking {
        settle(registry, &mut jobs, tracked, outcome);
    }
    jobs.completed.push_front(job);
    jobs.completed.truncate(RETAIN);
    let NotificationTarget::Inbox(owner) = target else {
        match result {
            Ok(delivery) => *state = delivery.state,
            Err(error) => tracing::error!(%error, id),
        }
        jobs.ready.notify_waiters();
        return;
    };
    let inbox = jobs.inboxes.entry(owner).or_default();
    let ui = match result {
        Ok(delivery) => {
            *state = delivery.state;
            if let Some(message) = delivery.model {
                inbox.sequence += 1;
                let sequence = inbox.sequence;
                inbox.delivery.push_back((sequence, message));
            }
            delivery.ui.map(|text| {
                let call = tracking.map(|tracked| tracked.invocation.call);
                Ok(Notice { call, text })
            })
        }
        Err(error) => {
            let failure = Err(error);
            Some(failure)
        }
    };
    drop(state);
    if let Some(message) = ui {
        inbox.notifications.push_back(message);
    }
    jobs.ready.notify_waiters();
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
    for notice in inbox.notifications.drain(..) {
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
                inbox.notifications.iter().any(Result::is_err) || !inbox.delivery.is_empty()
            });
            if pending || !jobs.running.iter().any(|job| {
                matches!(&job.target, NotificationTarget::Inbox(owner) if *owner == registry.owner)
                    && job.group.requires_delivery
            }) {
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
                && let Some(notice) = inbox.notifications.pop_front()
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

pub async fn pending(registry: &Registry) -> Option<(u64, String)> {
    let jobs = registry.shared.lock().await;
    let inbox = jobs.inboxes.get(&registry.owner)?;
    if matches!(inbox.mode, DeliveryMode::Handoff) {
        return None;
    }
    let (sequence, _) = inbox.delivery.back()?;
    let report = inbox
        .delivery
        .iter()
        .map(|(_, message)| message.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let through = *sequence;
    drop(jobs);
    Some((through, report))
}

pub async fn acknowledge(registry: &Registry, through: u64) {
    let mut jobs = registry.shared.lock().await;
    if let Some(inbox) = jobs.inboxes.get_mut(&registry.owner) {
        inbox.delivery.retain(|(sequence, _)| *sequence > through);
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
    registry.owner == Owner::Main || registry.owner == job.owner
}

pub async fn release(registry: &Registry) -> Result<(), ShutdownError> {
    let mut jobs = registry.shared.lock().await;
    for job in &mut jobs.running {
        if job.owner == registry.owner {
            job.owner = Owner::Main;
            job.target = NotificationTarget::Retired;
        }
    }
    let previous = jobs.inboxes.remove(&registry.owner);
    drop(jobs);
    if let Some(inbox) = previous {
        for notice in inbox.notifications {
            if let Err(error) = notice {
                let reason = completion_failure(&error);
                let failure = ShutdownError::Delivery(reason);
                return Err(failure);
            }
        }
    }
    Ok(())
}

pub async fn stop_all(registry: &Registry) {
    let mut jobs = registry.shared.lock().await;
    for job in &mut jobs.running {
        job.cancel = None;
    }
}

pub async fn shutdown(registry: &Registry) -> Result<(), ShutdownError> {
    stop_all(registry).await;
    let deadline = std::time::Duration::from_secs(2);
    let wait = wait_for_idle(registry);
    if let Err(error) = tokio::time::timeout(deadline, wait).await {
        tracing::error!(%error);
        return Err(ShutdownError::Timeout);
    }
    Ok(())
}

async fn wait_for_idle(registry: &Registry) {
    loop {
        let ready = {
            let jobs = registry.shared.lock().await;
            if jobs.running.is_empty() {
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
        Action::Snapshot => {
            let jobs = registry.shared.lock().await;
            let rows = jobs
                .running
                .iter()
                .chain(&jobs.completed)
                .filter(|job| visible(registry, job))
                .map(row)
                .collect::<Vec<_>>();
            drop(jobs);
            json!({"rows":rows})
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
            let bytes = job.tail.iter().copied().collect::<Vec<_>>();
            let entry = row(job);
            drop(jobs);
            json!({"rows":[entry],"tail":String::from_utf8_lossy(&bytes)})
        }
        Action::Cancel { id } => {
            let mut jobs = registry.shared.lock().await;
            let Some(job) = jobs
                .running
                .iter_mut()
                .find(|job| job.id == id && visible(registry, job))
            else {
                let inactive = json!({"inactive":id});
                return Ok(inactive);
            };
            job.cancel = None;
            "stopping".clone_into(&mut job.outcome);
            let entry = row(job);
            drop(jobs);
            json!({"rows":[entry]})
        }
        Action::Launch(request) => {
            let declared = policy(file, "job-requires-delivery", &[&request.mode]).await?;
            let delivery = serde_json::from_str(&declared)?;
            let timeout = shell::command_timeout(file, request.timeout).await?;
            let mut jobs = registry.shared.lock().await;
            launch(registry, &mut jobs, file, request, delivery, timeout)
        }
        Action::Notice { text } => json!({"notice":text}),
    };
    Ok(event)
}

fn launch(
    registry: &Registry,
    jobs: &mut Jobs,
    file: Option<&Path>,
    request: Launch,
    requires_delivery: bool,
    timeout: u64,
) -> Value {
    let commands = request.commands;
    if commands.is_empty() || commands.len() > LIMIT {
        return json!({"limit":LIMIT});
    }
    if commands
        .iter()
        .any(|command| command.trim().is_empty() || command.len() > TAIL)
    {
        return json!({"bytes":TAIL});
    }
    let free = LIMIT - jobs.running.len();
    if commands.len() > free {
        return json!({"free":free});
    }
    let group = Arc::new(Group {
        file: file.map(Path::to_owned),
        first: jobs.next + 1,
        mode: request.mode,
        requires_delivery,
        state: Mutex::default(),
    });
    let mut rows = Vec::new();
    for (index, command) in commands.into_iter().enumerate() {
        let tracking = registry.invocation.clone().map(|invocation| Tracking {
            index,
            invocation,
            owner: registry.owner.clone(),
        });
        let running = operation::start();
        jobs.next += 1;
        let id = jobs.next;
        let (cancel, stopped) = oneshot::channel();
        if let Err(error) = background(registry, id, &command, timeout, stopped) {
            rows.push(json!({"error":error.to_string()}));
            if let Some(tracked) = &tracking {
                let failed = operation::settle(running, Outcome::Error);
                track(registry, jobs, tracked, failed);
            }
            continue;
        }
        let started = Event::JobStart {
            command: command.clone(),
            id,
        };
        events::emit(&registry.events, &started);
        if let Some(tracked) = &tracking {
            track(registry, jobs, tracked, running);
        }
        let recipient = registry.owner.clone();
        let job = Job {
            events: registry.events.clone(),
            group: Arc::clone(&group),
            id,
            command,
            outcome: "running".to_owned(),
            target: NotificationTarget::Inbox(recipient),
            owner: registry.owner.clone(),
            cancel: Some(cancel),
            tail: VecDeque::new(),
            tracking,
        };
        let summary = row(&job);
        rows.push(summary);
        jobs.running.push(job);
    }
    json!({"rows":rows})
}
