//! A per-Pank registry, shared by the UI and all tool rounds, never serialized.
use crate::tools;
use std::{collections::VecDeque, sync::Arc};
use tokio::sync::{Mutex, oneshot};

const LIMIT: usize = 8;
const RETAIN: usize = 32;
const TAIL: usize = 4096;

pub type Registry = Arc<Mutex<Jobs>>;

#[derive(Default)]
pub struct Jobs {
    completed: VecDeque<Job>,
    next: u64,
    running: Vec<Job>,
}

struct Job {
    cancel: Option<oneshot::Sender<()>>,
    command: String,
    id: u64,
    outcome: String,
    tail: VecDeque<u8>,
}

#[derive(serde::Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Request {
    List,
    Start { command: String },
    Status { id: u64 },
    Stop { id: u64 },
}

fn describe(job: &Job) -> String {
    format!("Job {} [{}]: {}", job.id, job.outcome, job.command)
}

pub async fn append(registry: &Registry, id: u64, bytes: &[u8]) {
    let mut jobs = registry.lock().await;
    if let Some(job) = jobs.running.iter_mut().find(|job| job.id == id) {
        job.tail.extend(bytes);
        let excess = job.tail.len().saturating_sub(TAIL);
        job.tail.drain(..excess);
    }
}

pub async fn finish(registry: &Registry, id: u64, outcome: String) {
    let mut jobs = registry.lock().await;
    if let Some(index) = jobs.running.iter().position(|job| job.id == id) {
        let mut job = jobs.running.remove(index);
        job.cancel = None;
        job.outcome = outcome;
        jobs.completed.push_front(job);
        jobs.completed.truncate(RETAIN);
    }
}

pub async fn list(registry: &Registry) -> String {
    let jobs = registry.lock().await;
    if jobs.running.is_empty() && jobs.completed.is_empty() {
        return "No background jobs.".to_owned();
    }
    jobs.running
        .iter()
        .chain(&jobs.completed)
        .map(describe)
        .collect::<Vec<_>>()
        .join("\n")
}

pub async fn status(registry: &Registry, id: u64) -> String {
    let jobs = registry.lock().await;
    let Some(job) = jobs
        .running
        .iter()
        .chain(&jobs.completed)
        .find(|job| job.id == id)
    else {
        return format!("Unknown job {id}");
    };
    let heading = describe(job);
    let bytes = job.tail.iter().copied().collect::<Vec<_>>();
    drop(jobs);
    let tail = String::from_utf8_lossy(&bytes);
    format!("{heading}\n{tail}")
}

pub async fn stop(registry: &Registry, id: u64) -> String {
    let mut jobs = registry.lock().await;
    let Some(job) = jobs.running.iter_mut().find(|job| job.id == id) else {
        return format!("No running job {id}");
    };
    job.cancel = None;
    "stopping".clone_into(&mut job.outcome);
    let message = describe(job);
    drop(jobs);
    message
}

pub async fn shutdown(registry: &Registry) {
    let mut jobs = registry.lock().await;
    for job in &mut jobs.running {
        job.cancel = None;
    }
    drop(jobs);
    let delay = std::time::Duration::from_millis(10);
    for _attempt in 0_u16..200 {
        if registry.lock().await.running.is_empty() {
            break;
        }
        tokio::time::sleep(delay).await;
    }
}

pub async fn execute(registry: &Registry, args: &str) -> String {
    let request = match serde_json::from_str::<Request>(args) {
        Ok(value) => value,
        Err(error) => return format!("Invalid background arguments: {error}"),
    };
    let command = match request {
        Request::List => return list(registry).await,
        Request::Status { id } => return status(registry, id).await,
        Request::Stop { id } => return stop(registry, id).await,
        Request::Start { command } => command,
    };
    let mut jobs = registry.lock().await;
    if jobs.running.len() >= LIMIT {
        return "Eight jobs already running".to_owned();
    }
    if command.trim().is_empty() || command.len() > TAIL {
        return "Command must be 1-4096 bytes".to_owned();
    }
    jobs.next += 1;
    let id = jobs.next;
    let (cancel, stopped) = oneshot::channel();
    if let Err(error) = tools::background(registry, id, &command, stopped) {
        return format!("Job launch failed: {error}");
    }
    let job = Job {
        id,
        command,
        outcome: "running".to_owned(),
        cancel: Some(cancel),
        tail: VecDeque::new(),
    };
    let message = describe(&job);
    jobs.running.push(job);
    message
}
