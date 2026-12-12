//! A per-Pank registry, shared by the UI and all tool rounds, never serialized.
use crate::tools;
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
    batches: BTreeMap<u64, Vec<String>>,
    completed: VecDeque<Job>,
    delivery: VecDeque<(u64, String)>,
    next: u64,
    notifications: VecDeque<String>,
    ready: Arc<Notify>,
    running: Vec<Job>,
    sequence: u64,
}

struct Job {
    batch: Option<u64>,
    cancel: Option<oneshot::Sender<()>>,
    command: String,
    id: u64,
    notify: bool,
    outcome: String,
    tail: VecDeque<u8>,
}

#[derive(serde::Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    List,
    Start {
        command: String,
        #[serde(default)]
        notify_on_exit: bool,
    },
    StartBatch {
        commands: Vec<String>,
    },
    Status {
        id: u64,
    },
    Stop {
        id: u64,
    },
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
        if job.notify {
            notify(&mut jobs, &job);
        }
        jobs.completed.push_front(job);
        jobs.completed.truncate(RETAIN);
    }
}

fn notify(jobs: &mut Jobs, job: &Job) {
    let status = format!("Job {} [{}]", job.id, job.outcome);
    let notice = if let Some(batch) = job.batch {
        jobs.batches.entry(batch).or_default().push(status);
        if jobs.running.iter().any(|other| other.batch == Some(batch)) {
            return;
        }
        let Some(results) = jobs.batches.remove(&batch) else {
            return;
        };
        let report = results.join("; ");
        format!("Batch {batch} complete: {report}")
    } else {
        status
    };
    jobs.sequence += 1;
    let copy = notice.clone();
    jobs.delivery.push_back((jobs.sequence, copy));
    jobs.notifications.push_back(notice);
    jobs.ready.notify_one();
}

pub async fn next_notice(registry: &Registry) -> String {
    loop {
        let ready = {
            let mut jobs = registry.lock().await;
            if let Some(notice) = jobs.notifications.pop_front() {
                return notice;
            }
            Arc::clone(&jobs.ready)
        };
        ready.notified().await;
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

pub async fn stop_all(registry: &Registry) {
    let mut jobs = registry.lock().await;
    for job in &mut jobs.running {
        job.cancel = None;
    }
}

pub async fn shutdown(registry: &Registry) {
    stop_all(registry).await;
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
    let (commands, notify, batch) = match request {
        Request::List => return list(registry).await,
        Request::Status { id } => return status(registry, id).await,
        Request::Stop { id } => return stop(registry, id).await,
        Request::Start {
            command,
            notify_on_exit,
        } => (vec![command], notify_on_exit, false),
        Request::StartBatch { commands } => (commands, true, true),
    };
    if commands.is_empty() || commands.len() > LIMIT {
        return "Expected 1-8 commands".to_owned();
    }
    if commands
        .iter()
        .any(|command| command.trim().is_empty() || command.len() > TAIL)
    {
        return "Command must be 1-4096 bytes".to_owned();
    }
    let mut jobs = registry.lock().await;
    if jobs.running.len() == LIMIT {
        return "Eight jobs already running".to_owned();
    }
    if jobs.running.len() + commands.len() > LIMIT {
        return "Not enough free job slots".to_owned();
    }
    let group = batch.then_some(jobs.next + 1);
    let mut reports = Vec::new();
    for command in commands {
        let report = launch(registry, &mut jobs, command, notify, group);
        reports.push(report);
    }
    drop(jobs);
    reports.join("\n")
}

fn launch(
    registry: &Registry,
    jobs: &mut Jobs,
    command: String,
    notify: bool,
    batch: Option<u64>,
) -> String {
    jobs.next += 1;
    let id = jobs.next;
    let (cancel, stopped) = oneshot::channel();
    if let Err(error) = tools::background(registry, id, &command, stopped) {
        return format!("Job launch failed: {error}");
    }
    let job = Job {
        batch,
        notify,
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
