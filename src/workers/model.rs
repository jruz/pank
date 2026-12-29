use crate::{
    chat, context, delay::Delay, instructions, jobs, roles, sessions, steering::Steering, tool_log,
    transcript,
};
use futures_util::stream;
use std::{collections, path, sync};
use tokio::{
    sync::{mpsc, watch},
    task,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Worker job cleanup failed: {0}")]
    Cleanup(#[from] jobs::ShutdownError),
    #[error("Worker execution failed: {0}")]
    Execution(#[from] chat::Error),
    #[error(transparent)]
    Instructions(#[from] instructions::Error),
    #[error(transparent)]
    Join(#[from] task::JoinError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("Subagent {0} is unavailable")]
    Missing(String),
    #[error("Missing worker workspace")]
    MissingWorkspace,
    #[error("{0}; {1}")]
    Multiple(Box<Self>, Box<Self>),
    #[error("Worker request not started")]
    NotStarted,
    #[error("agent.gleam: worker-failure: {0}")]
    Notification(std::io::Error),
    #[error("A worker requires a selected session")]
    Owner,
    #[error(transparent)]
    Save(#[from] sessions::Error),
    #[error("Invalid model settings for subagent {role}: {source}")]
    Settings { role: String, source: roles::Error },
    #[error("Invalid subagent workspace: {0}")]
    Workspace(#[from] std::io::Error),
}

#[derive(Clone)]
pub struct Launch {
    pub client: reqwest::Client,
    pub edit_strategy: crate::edit::Strategy,
    pub experiment: Option<crate::experiment::Recorder>,
    pub handlers: path::PathBuf,
    pub instructions: path::PathBuf,
    pub port: Option<u16>,
    pub request_retries: u32,
    pub response_timeout: Option<std::time::Duration>,
    pub resume_after_limit: bool,
    pub root: path::PathBuf,
}

#[derive(Clone)]
pub struct SessionId(pub String);

#[derive(Default)]
pub struct Pool {
    pub entries: collections::BTreeMap<usize, Worker>,
    pub jobs: jobs::Registry,
    pub last_id: usize,
    pub notices: collections::VecDeque<String>,
    pub owner: Option<SessionId>,
    pub policies: stream::FuturesUnordered<Notification>,
    pub retired: Vec<Retired>,
    pub tasks: task::JoinSet<Completion>,
}

pub struct Retired {
    pub messages: collections::VecDeque<String>,
    pub policy: path::PathBuf,
    pub role: String,
    pub session: String,
}

pub enum State {
    Running(Running),
    Settled(Finished),
}

pub struct Finished {
    pub destination: Destination,
    pub settlement: sync::Arc<Settlement>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Destination {
    Failed(#[serde(skip)] Box<Session>),
    Ready(#[serde(skip)] Box<Session>),
    SaveFailed(#[serde(skip)] Box<Session>),
}

pub struct Running {
    pub progress: watch::Receiver<chat::Metrics>,
    pub task: task::AbortHandle,
    pub updates: mpsc::Receiver<chat::Update>,
}

pub enum Preparation {
    Assigned,
    Prepared,
}

pub struct Session {
    pub history: context::Conversation,
    pub id: usize,
    pub launch: Launch,
    pub preparation: Preparation,
    pub role: roles::Role,
}

pub enum Lifecycle {
    Active,
    Retiring,
}

pub type Waiter = tokio::sync::oneshot::Sender<Result<String, String>>;

pub struct Worker {
    pub assignment: String,
    pub delay: Option<Delay>,
    pub lifecycle: Lifecycle,
    pub model: String,
    pub name: String,
    pub output: String,
    pub pending: Steering,
    pub policy: path::PathBuf,
    pub registry: jobs::Registry,
    pub session: String,
    pub state: State,
    pub tokens: Option<u32>,
    pub tools: sync::Arc<tool_log::History>,
    pub waiters: Vec<Waiter>,
    pub window: Option<u32>,
}

#[derive(serde::Serialize)]
#[serde(tag = "outcome", content = "error", rename_all = "snake_case")]
pub enum Outcome {
    Completed,
    Failed(String),
}

#[derive(serde::Serialize)]
pub enum Report {
    #[serde(rename = "Err")]
    Failed(String),
    #[serde(rename = "Ok")]
    Succeeded(()),
}

#[derive(serde::Serialize)]
pub struct Settlement {
    pub cleanup: Report,
    pub id: String,
    #[serde(flatten)]
    pub outcome: Outcome,
    pub resuming: bool,
    pub revision: Option<crate::review::Observation>,
    pub role: String,
    pub save: Report,
}

pub type Notification =
    std::pin::Pin<Box<dyn Future<Output = Result<Option<String>, Error>> + Send + Sync>>;

pub struct Completion {
    pub cleanup: Result<(), jobs::ShutdownError>,
    pub registry: jobs::Registry,
    pub result: Result<chat::Reply, Error>,
    pub save: Result<(), sessions::Error>,
    pub session: Box<Session>,
}

pub fn user(message: &str) -> serde_json::Value {
    serde_json::json!({"role":"user","content":message})
}

pub fn active_count(pool: &Pool) -> u32 {
    let count = pool.tasks.len();
    match u32::try_from(count) {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!(%error);
            u32::MAX
        }
    }
}

pub fn notify(pool: &Pool, id: &str, role: &str, state: crate::events::WorkerState) {
    let emitter = jobs::emitter(&pool.jobs);
    let active = active_count(pool);
    let event = crate::events::Event::WorkerTransition {
        active,
        id: id.to_owned(),
        role: role.to_owned(),
        state,
    };
    crate::events::emit(emitter, &event);
}

pub fn drain(worker: &mut Worker) {
    let State::Running(running) = &mut worker.state else {
        return;
    };
    let Worker {
        delay,
        output,
        tools,
        ..
    } = worker;
    for _ in 0..running.updates.len() {
        let update = match running.updates.try_recv() {
            Ok(event) => event,
            Err(error) => {
                tracing::debug!(%error);
                break;
            }
        };
        apply(tools, output, delay, update);
    }
}

fn discard(output: &mut String, message: &str) {
    if let Some(kept) = output.strip_suffix(message) {
        let length = kept.len();
        output.truncate(length);
    }
}

pub fn apply(
    tools: &mut sync::Arc<tool_log::History>,
    output: &mut String,
    delay: &mut Option<Delay>,
    update: chat::Update,
) {
    let tools = sync::Arc::make_mut(tools);
    match update {
        chat::Update::Accepted | chat::Update::Resumed => *delay = None,
        chat::Update::Discarded(messages) => {
            for message in messages.iter().rev() {
                discard(output, message);
            }
        }
        chat::Update::Waiting(waiting) => *delay = Some(waiting),
        chat::Update::MessageEnd
        | chat::Update::MessageStart
        | chat::Update::Notice(_)
        | chat::Update::Reasoning(_)
        | chat::Update::Switched(_) => {}
        chat::Update::Failed { .. }
        | chat::Update::Edited { .. }
        | chat::Update::Finished { .. }
        | chat::Update::Progress(_)
        | chat::Update::Started { .. }
        | chat::Update::Tool { .. } => transcript::tool(tools, update),
        chat::Update::MessageUpdate(value) => output.push_str(&value),
        chat::Update::Steered(_) => {
            output.clear();
        }
    }
}
