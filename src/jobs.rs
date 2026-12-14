//! A per-Pank registry, shared by the UI and all tool rounds, never serialized.
use crate::{hooks, runtime, tools};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};
use tokio::sync::{Mutex, Notify, oneshot};

const LIMIT: usize = 8;
const RETAIN: usize = 32;
const TAIL: usize = 4096;

pub type Registry = Arc<Mutex<Jobs>>;

#[derive(Default)]
pub struct Jobs {
    completed: VecDeque<Job>,
    delivery: VecDeque<(u64, String)>,
    next: u64,
    notifications: VecDeque<Result<String, Error>>,
    ready: Arc<Notify>,
    running: Vec<Job>,
    sequence: u64,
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
    group: Arc<Group>,
    id: u64,
    outcome: String,
    tail: VecDeque<u8>,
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
    #[serde(default, deserialize_with = "tools::explicit_timeout")]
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
enum Error {
    #[error("agent.scm: {0}")]
    Json(#[from] serde_json::Error),
    #[error("agent.scm: {0}")]
    Policy(&'static str),
    #[error(transparent)]
    Tool(#[from] tools::Error),
}

#[derive(Debug, thiserror::Error)]
pub enum ShutdownError {
    #[error("background job shutdown timed out after 2 seconds")]
    Timeout,
}

async fn policy(
    file: Option<&Path>,
    function: &'static str,
    args: &[&str],
) -> Result<String, Error> {
    let missing = Error::Policy(function);
    hooks::policy(file, runtime::AGENT, function, args)
        .await
        .map_err(Error::Policy)?
        .ok_or(missing)
}

fn row(job: &Job) -> Value {
    json!([job.id, job.outcome, job.command])
}

pub async fn append(registry: &Registry, id: u64, bytes: &[u8]) {
    let mut jobs = registry.lock().await;
    if let Some(job) = jobs.running.iter_mut().find(|job| job.id == id) {
        job.tail.extend(bytes);
        let excess = job.tail.len().saturating_sub(TAIL);
        job.tail.drain(..excess);
    }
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

pub async fn finish(registry: &Registry, id: u64, outcome: String) {
    let group = {
        let jobs = registry.lock().await;
        let Some(job) = jobs.running.iter().find(|job| job.id == id) else {
            return;
        };
        let shared = Arc::clone(&job.group);
        drop(jobs);
        shared
    };
    let mut state = group.state.lock().await;
    let remaining = registry
        .lock()
        .await
        .running
        .iter()
        .filter(|job| job.id != id && Arc::ptr_eq(&job.group, &group))
        .count();
    let result = completion(&group, id, &outcome, remaining, &state).await;
    let mut jobs = registry.lock().await;
    if let Some(index) = jobs.running.iter().position(|job| job.id == id) {
        let mut job = jobs.running.remove(index);
        job.cancel = None;
        job.outcome = outcome;
        jobs.completed.push_front(job);
        jobs.completed.truncate(RETAIN);
    }
    let ui = match result {
        Ok(delivery) => {
            *state = delivery.state;
            if let Some(message) = delivery.model {
                jobs.sequence += 1;
                let sequence = jobs.sequence;
                jobs.delivery.push_back((sequence, message));
            }
            delivery.ui.map(Ok)
        }
        Err(error) => {
            let failure = Err(error);
            Some(failure)
        }
    };
    drop(state);
    if let Some(message) = ui {
        jobs.notifications.push_back(message);
    }
    jobs.ready.notify_waiters();
}

fn completion_failure(error: &Error) -> String {
    format!("job-complete: {error}")
}

pub async fn take_worker_failures(registry: &Registry) -> Vec<String> {
    let mut jobs = registry.lock().await;
    let mut failures = Vec::new();
    for notice in jobs.notifications.drain(..) {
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
            let jobs = registry.lock().await;
            if jobs.notifications.iter().any(Result::is_err)
                || !jobs.delivery.is_empty()
                || !jobs.running.iter().any(|job| job.group.requires_delivery)
            {
                return;
            }
            Arc::clone(&jobs.ready).notified_owned()
        };
        ready.await;
    }
}

pub async fn next_notice(registry: &Registry) -> String {
    loop {
        let ready = {
            let mut jobs = registry.lock().await;
            if let Some(notice) = jobs.notifications.pop_front() {
                return match notice {
                    Ok(message) => message,
                    Err(error) => completion_failure(&error),
                };
            }
            Arc::clone(&jobs.ready).notified_owned()
        };
        ready.await;
    }
}

pub async fn pending(registry: &Registry) -> Option<(u64, String)> {
    let jobs = registry.lock().await;
    let (sequence, _) = jobs.delivery.back()?;
    let report = jobs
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
    let mut jobs = registry.lock().await;
    jobs.delivery.retain(|(sequence, _)| *sequence > through);
}

pub async fn outcomes(registry: &Registry) -> BTreeMap<String, String> {
    let jobs = registry.lock().await;
    jobs.running
        .iter()
        .chain(&jobs.completed)
        .map(|job| {
            let key = format!("Job {}", job.id);
            let status = job.outcome.clone();
            (key, status)
        })
        .collect()
}

pub async fn running(registry: &Registry) -> usize {
    registry.lock().await.running.len()
}

pub async fn stop_all(registry: &Registry) {
    let mut jobs = registry.lock().await;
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
            let jobs = registry.lock().await;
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

async fn workflow(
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
            let jobs = registry.lock().await;
            let rows = jobs
                .running
                .iter()
                .chain(&jobs.completed)
                .map(row)
                .collect::<Vec<_>>();
            drop(jobs);
            json!({"rows":rows})
        }
        Action::Inspect { id } => {
            let jobs = registry.lock().await;
            let Some(job) = jobs
                .running
                .iter()
                .chain(&jobs.completed)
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
            let mut jobs = registry.lock().await;
            let Some(job) = jobs.running.iter_mut().find(|job| job.id == id) else {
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
            let timeout = tools::command_timeout(file, request.timeout).await?;
            let mut jobs = registry.lock().await;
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
    for command in commands {
        jobs.next += 1;
        let id = jobs.next;
        let (cancel, stopped) = oneshot::channel();
        if let Err(error) = tools::background(registry, id, &command, timeout, stopped) {
            rows.push(json!({"error":error.to_string()}));
            continue;
        }
        let job = Job {
            group: Arc::clone(&group),
            id,
            command,
            outcome: "running".to_owned(),
            cancel: Some(cancel),
            tail: VecDeque::new(),
        };
        let summary = row(&job);
        rows.push(summary);
        jobs.running.push(job);
    }
    json!({"rows":rows})
}
