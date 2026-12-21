use super::{execution, settlement};
use crate::{chat, context, instructions, jobs, sessions};
use crate::{orchestration, roles, tool_log};
use futures_util::{StreamExt as _, future, stream};
use std::{collections, mem, path, sync, time};
use tokio::{
    sync::{mpsc, watch},
    task,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Worker job cleanup failed: {0}")]
    Cleanup(#[from] jobs::ShutdownError),
    #[error(transparent)]
    Clock(#[from] time::SystemTimeError),
    #[error("Worker execution failed: {0}")]
    Execution(#[from] chat::Error),
    #[error(transparent)]
    Instructions(#[from] instructions::Error),
    #[error(transparent)]
    Join(#[from] task::JoinError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("Expected a nonempty message up to {0} characters")]
    Message(usize),
    #[error("Subagent {0} is unavailable")]
    Missing(usize),
    #[error("{0}; {1}")]
    Multiple(Box<Self>, Box<Self>),
    #[error("Worker request not started")]
    NotStarted,
    #[error("agent.scm: worker-failure: {0}")]
    Notification(&'static str),
    #[error("A worker requires a selected session")]
    Owner,
    #[error("Unknown subagent role: {0}")]
    Role(String),
    #[error(transparent)]
    Save(#[from] sessions::Error),
}

#[derive(serde::Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Close { id: usize },
    CloseAll,
    Spawn { message: String, role: String },
    Steer { id: usize, message: String },
}

#[derive(Clone)]
pub struct Launch {
    pub client: reqwest::Client,
    pub handlers: path::PathBuf,
    pub instructions: path::PathBuf,
    pub port: Option<u16>,
    pub root: path::PathBuf,
}

#[derive(Clone)]
pub struct SessionId(String);

#[derive(Default)]
pub struct Pool {
    pub entries: collections::BTreeMap<usize, Worker>,
    pub jobs: jobs::Registry,
    pub last_id: usize,
    pub notices: collections::VecDeque<String>,
    pub owner: Option<SessionId>,
    pub policies: stream::FuturesUnordered<Notification>,
    pub retired: Vec<(usize, path::PathBuf, collections::VecDeque<String>)>,
    pub tasks: task::JoinSet<Completion>,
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
    ContextStop,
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
    pub key: String,
    pub launch: Launch,
    pub owner: SessionId,
    pub preparation: Preparation,
    pub role: roles::Role,
}

pub enum Lifecycle {
    Active,
    Retiring,
}

pub struct Worker {
    pub assignment: String,
    pub lifecycle: Lifecycle,
    pub model: String,
    pub name: String,
    pub output: String,
    pub pending: chat::Steering,
    pub policy: path::PathBuf,
    pub registry: jobs::Registry,
    pub state: State,
    pub tokens: Option<u32>,
    pub tools: sync::Arc<tool_log::History>,
}

#[derive(serde::Serialize)]
#[serde(tag = "outcome", content = "error", rename_all = "snake_case")]
pub enum Outcome {
    Completed,
    ContextStop,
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
    pub id: usize,
    #[serde(flatten)]
    pub outcome: Outcome,
    pub rejected: Vec<String>,
    pub resuming: bool,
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

fn spawn(
    pool: &mut Pool,
    launch: Launch,
    name: String,
    role: roles::Role,
    message: String,
) -> Result<String, Error> {
    let owner = pool.owner.as_ref().ok_or(Error::Owner)?;
    let id = pool.last_id + 1;
    let elapsed = time::SystemTime::now().duration_since(time::UNIX_EPOCH)?;
    let key = format!("worker-{}-{id}", elapsed.as_nanos());
    let registry = jobs::worker(&pool.jobs, &key);
    let path = launch.root.join("rust").join(format!("{key}.json"));
    let model = role.provider.model.clone();
    let cache_key = key.clone();
    let history = context::Conversation {
        cache_key: Some(cache_key),
        history: vec![user(&message)],
        ..context::Conversation::default()
    };
    let policy = launch.handlers.with_file_name("agent.scm");
    let session = Box::new(Session {
        id,
        history,
        role,
        launch,
        key,
        owner: owner.clone(),
        preparation: Preparation::Assigned,
    });
    let pending = chat::steering();
    let state = execution::begin(&mut pool.tasks, session, &registry, &pending);
    let worker = Worker {
        lifecycle: Lifecycle::Active,
        name,
        model,
        pending,
        policy,
        registry,
        state,
        tools: sync::Arc::default(),
        output: String::new(),
        assignment: message,
        tokens: None,
    };
    pool.last_id = id;
    pool.entries.insert(id, worker);
    Ok(format!("Queued {id}: {}", path.display()))
}

pub fn dispatch(
    pool: &mut Pool,
    launch: &Launch,
    roles: &roles::Roles,
    raw: &str,
    limit: usize,
) -> Result<String, Error> {
    let action: Action = serde_json::from_str(raw)?;
    if let Action::Spawn { message, .. } | Action::Steer { message, .. } = &action
        && (message.trim().is_empty() || message.chars().count() > limit)
    {
        let error = Error::Message(limit);
        return Err(error);
    }
    match action {
        Action::Spawn { role, message } => {
            let Some(config) = roles.get(&role) else {
                let error = Error::Role(role);
                return Err(error);
            };
            let config = config.clone();
            let launch = launch.clone();
            spawn(pool, launch, role, config, message)
        }
        Action::CloseAll => {
            let ids = close_all(pool);
            Ok(format!("Closed {ids:?}"))
        }
        Action::Steer { id, message } => {
            steer(pool, id, message)?;
            Ok(format!("Queued steering for {id}"))
        }
        Action::Close { id } => {
            let missing = Error::Missing(id);
            let worker = pool.entries.remove(&id).ok_or(missing)?;
            release_settled(pool, worker);
            Ok(format!("Closed {id}"))
        }
    }
}

fn steer(pool: &mut Pool, id: usize, message: String) -> Result<(), Error> {
    let missing = Error::Missing(id);
    let mut worker = pool.entries.remove(&id).ok_or(missing)?;
    match &worker.state {
        State::Settled(finished) if matches!(finished.destination, Destination::ContextStop) => {
            pool.entries.insert(id, worker);
            let error = Error::Missing(id);
            return Err(error);
        }
        State::Running(_) | State::Settled(_) => (),
    }
    let queued = message.clone();
    chat::steer(&worker.pending, queued);
    worker.assignment = message;
    let worker = resume(&mut pool.tasks, worker);
    pool.entries.insert(id, worker);
    Ok(())
}

pub fn resume(tasks: &mut task::JoinSet<Completion>, mut worker: Worker) -> Worker {
    if let State::Settled(Finished {
        destination:
            Destination::Ready(session)
            | Destination::Failed(session)
            | Destination::SaveFailed(session),
        ..
    }) = worker.state
    {
        worker.output.clear();
        worker.state = execution::begin(tasks, session, &worker.registry, &worker.pending);
    }
    worker
}

pub fn running(pool: &Pool) -> usize {
    pool.tasks.len() + pool.policies.len()
}

pub fn active(pool: &Pool) -> usize {
    pool.entries
        .values()
        .filter(|worker| match &worker.state {
            State::Running(running) => !running.task.is_finished(),
            State::Settled(_) => false,
        })
        .count()
}

pub fn cancel_running(pool: &mut Pool) -> Vec<usize> {
    pool.entries
        .extract_if(.., |_, worker| matches!(&worker.state, State::Running(running) if !running.task.is_finished()))
        .map(|(id, _)| id)
        .collect()
}

fn settle_release(pool: &Pool, registry: jobs::Registry, settled: Result<(), Error>) {
    let release = Box::pin(async move {
        let released = jobs::release(&registry).await;
        orchestration::finish(settled, released, Error::Multiple)?;
        Ok(None)
    });
    pool.policies.push(release);
}

fn release_settled(pool: &Pool, worker: Worker) {
    if matches!(worker.state, State::Settled(_)) {
        let settled = Ok(());
        settle_release(pool, worker.registry, settled);
    }
}

pub fn close_all(pool: &mut Pool) -> Vec<usize> {
    let mut ids = Vec::new();
    for (id, worker) in mem::take(&mut pool.entries) {
        ids.push(id);
        release_settled(pool, worker);
    }
    ids
}

pub fn retire(pool: &mut Pool) -> Result<(), Error> {
    for (id, mut worker) in mem::take(&mut pool.entries) {
        if matches!(worker.lifecycle, Lifecycle::Retiring) {
            pool.entries.insert(id, worker);
            continue;
        }
        worker.lifecycle = Lifecycle::Retiring;
        if let State::Running(running) = &mut worker.state {
            running.updates.close();
            drain(&mut worker);
        }
        let messages = chat::take_steering(&worker.pending);
        let policy = worker.policy.clone();
        pool.retired.push((id, policy, messages));
        match worker.state {
            State::Running(_) => {
                pool.entries.insert(id, worker);
            }
            State::Settled(_) => release_settled(pool, worker),
        }
    }
    let mut result = Ok(());
    while let Some(done) = pool.tasks.try_join_next() {
        let settled = match done {
            Ok(done) => complete(pool, done),
            Err(error) => {
                let failure = Error::Join(error);
                Err(failure)
            }
        };
        result = orchestration::finish(result, settled, Error::Multiple);
    }
    result
}

pub async fn shutdown(pool: &mut Pool) -> Result<(), Error> {
    let mut result = retire(pool);
    for (id, policy, mut messages) in mem::take(&mut pool.retired) {
        let rejected = settlement::reject(id, &policy, &mut messages, &mut pool.notices).await;
        pool.notices.append(&mut messages);
        result = orchestration::finish(result, rejected, Error::Multiple);
    }
    while running(pool) > 0 {
        let next = advance(pool).await;
        result = orchestration::finish(result, next, Error::Multiple);
    }
    let notices = mem::take(&mut pool.notices);
    *pool = Pool {
        jobs: sync::Arc::clone(&pool.jobs),
        notices,
        owner: pool.owner.take(),
        ..Pool::default()
    };
    result
}

pub async fn select(pool: &mut Pool, owner: &str) -> Result<(), Error> {
    if owner.trim().is_empty() {
        return Err(Error::Owner);
    }
    if pool.owner.as_ref().is_none_or(|current| current.0 != owner) {
        shutdown(pool).await?;
        let key = owner.to_owned();
        let selected = SessionId(key);
        pool.owner = Some(selected);
    }
    Ok(())
}

pub fn owner(session: &Session) -> &str {
    &session.owner.0
}

pub fn drain(worker: &mut Worker) {
    let State::Running(running) = &mut worker.state else {
        return;
    };
    let Worker { tools, output, .. } = worker;
    for _ in 0..running.updates.len() {
        let update = match running.updates.try_recv() {
            Ok(event) => event,
            Err(error) => {
                tracing::debug!(%error);
                break;
            }
        };
        apply(tools, output, update);
    }
}

fn apply(tools: &mut sync::Arc<tool_log::History>, output: &mut String, update: chat::Update) {
    let tools = sync::Arc::make_mut(tools);
    match update {
        chat::Update::Accepted => {}
        chat::Update::Started { arguments, name } => tool_log::start(tools, name, arguments),
        chat::Update::Finished(value) => tool_log::finish(tools, value),
        chat::Update::Text(value) => output.push_str(&value),
        chat::Update::Tool(value) => tool_log::label(tools, value),
        chat::Update::Steered(_) => {
            output.clear();
        }
    }
}

async fn progress(entries: &mut collections::BTreeMap<usize, Worker>) {
    let mut events = entries
        .values_mut()
        .filter_map(|worker| {
            let Worker {
                tools,
                output,
                state,
                ..
            } = worker;
            let State::Running(running) = state else {
                return None;
            };
            let event = async move {
                tokio::select! {
                    Some(update) = running.updates.recv() => apply(tools, output, update),
                    Ok(()) = running.progress.changed() => (),
                    else => future::pending().await,
                }
            };
            Some(event)
        })
        .collect::<stream::FuturesUnordered<_>>();
    if events.next().await.is_none() {
        future::pending::<()>().await;
    }
}

pub async fn advance(pool: &mut Pool) -> Result<(), Error> {
    let completed = tokio::select! {
        () = progress(&mut pool.entries) => return Ok(()),
        Some(delivery) = pool.policies.next() => {
            pool.notices.extend(delivery?);
            return Ok(());
        },
        result = pool.tasks.join_next(), if !pool.tasks.is_empty() => result.transpose()?,
    };
    if let Some(done) = completed {
        complete(pool, done)?;
    }
    Ok(())
}

fn complete(pool: &mut Pool, done: Completion) -> Result<(), Error> {
    let id = done.session.id;
    if pool.entries.contains_key(&id) {
        let result = settlement::complete(pool, done);
        if pool
            .entries
            .get(&id)
            .is_some_and(|worker| matches!(worker.lifecycle, Lifecycle::Retiring))
            && let Some(worker) = pool.entries.remove(&id)
        {
            release_settled(pool, worker);
        }
        return result;
    }
    let registry = sync::Arc::clone(&done.registry);
    let settled = settlement::complete(pool, done);
    settle_release(pool, registry, settled);
    Ok(())
}

pub fn refresh(pool: &mut Pool) {
    for worker in pool.entries.values_mut() {
        drain(worker);
    }
}

pub fn pending(pool: &Pool) -> bool {
    !pool.notices.is_empty()
}

pub fn take(pool: &mut Pool) -> Option<String> {
    pool.notices.pop_front()
}
