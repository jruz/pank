use crate::{chat, context, jobs, provider, runtime, sessions};
use crate::{
    orchestration, tool_log,
    workers::{pool as workers, snapshot},
};
use futures_util::future;
use std::{collections, path, time};
use tokio::sync::{mpsc, watch};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Chat(#[from] chat::Error),
    #[error(transparent)]
    Cleanup(#[from] jobs::ShutdownError),
    #[error("Agent turn ended without metrics")]
    MissingMetrics,
    #[error("{0}; cleanup also failed: {1}")]
    Multiple(Box<Self>, Box<Self>),
    #[error(transparent)]
    Orchestration(#[from] orchestration::Error),
    #[error("{0}; saving the conversation also failed: {1}")]
    Persistence(Box<Self>, Box<Self>),
    #[error(transparent)]
    Sessions(#[from] sessions::Error),
    #[error(transparent)]
    Time(#[from] time::SystemTimeError),
    #[error(transparent)]
    Worker(#[from] workers::Error),
}

pub struct Execution {
    jobs: jobs::Registry,
    steering: chat::Steering,
    wake: bool,
    workers: workers::Pool,
}

pub struct Session {
    pub conversation: context::Conversation,
    pub execution: Execution,
    pub id: String,
    pub project: String,
    pub root: path::PathBuf,
}

struct Checkpoint {
    length: usize,
    omitted: collections::BTreeSet<usize>,
    tokens: Option<u32>,
}

pub enum Event {
    Finished(Result<Option<chat::Metrics>, chat::Error>),
    Job(String),
    Progress(chat::Metrics),
    Update(chat::Update),
    WorkersChanged,
}

type Request<'turn> = future::BoxFuture<'turn, Result<Option<chat::Metrics>, chat::Error>>;

pub struct Channels {
    pub delegation: Option<runtime::Delegation>,
    pub progress: watch::Sender<chat::Metrics>,
    pub steering: chat::Steering,
    pub updates: mpsc::Sender<chat::Update>,
}

pub struct Turn<'turn> {
    actions: mpsc::Receiver<runtime::Action>,
    parent: &'turn orchestration::Parent,
    progress: watch::Receiver<chat::Metrics>,
    request: Request<'turn>,
    steering: chat::Steering,
    updates: mpsc::Receiver<chat::Update>,
}

pub struct Activity {
    pub agents: usize,
    pub jobs: collections::BTreeMap<String, String>,
    pub processes: usize,
    pub worker_jobs: usize,
    pub worker_tools: usize,
    pub workers: Vec<tool_log::Snapshot>,
}

#[must_use]
pub fn execution(wake: bool) -> Execution {
    Execution {
        jobs: jobs::Registry::default(),
        steering: chat::steering(),
        wake,
        workers: workers::Pool::default(),
    }
}

fn identity() -> Result<String, Error> {
    let elapsed = time::SystemTime::now().duration_since(time::UNIX_EPOCH)?;
    let id = elapsed.as_nanos().to_string();
    Ok(id)
}

pub fn new(
    root: path::PathBuf,
    project: String,
    conversation: context::Conversation,
) -> Result<Session, Error> {
    let wake = !conversation.pending_notices.is_empty();
    let execution = execution(wake);
    let session = Session {
        id: identity()?,
        root,
        project,
        conversation,
        execution,
    };
    Ok(session)
}

pub async fn activate(session: &mut Session) -> Result<(), Error> {
    let owner = session
        .conversation
        .cache_key
        .get_or_insert_with(|| format!("pank-{}", session.id));
    workers::select(&mut session.execution.workers, owner).await?;
    Ok(())
}

pub async fn save(session: &mut Session) -> Result<(), sessions::Error> {
    sessions::save(
        &session.root,
        &session.project,
        &session.id,
        &session.conversation,
    )
    .await?;
    if !session.conversation.history.is_empty() {
        let id = session.id.clone();
        session.conversation.saved_id = Some(id);
    }
    Ok(())
}

pub async fn capture(session: &mut Session) -> Result<bool, Error> {
    let pool = &mut session.execution.workers;
    if workers::pending(pool) {
        while let Some(notice) = workers::take(pool) {
            session.conversation.pending_notices.push(notice);
        }
        save(session).await?;
        session.execution.wake = true;
    }
    Ok(session.execution.wake)
}

pub async fn replace(
    session: &mut Session,
    conversation: context::Conversation,
) -> Result<(), Error> {
    shutdown(session).await?;
    session.id = identity()?;
    let wake = !conversation.pending_notices.is_empty();
    session.execution = execution(wake);
    session.conversation = conversation;
    activate(session).await
}

pub async fn exchange<T, E, F>(
    session: &mut Session,
    draft: Option<String>,
    run: F,
    completed: fn(&T) -> bool,
) -> (Result<T, E>, Result<(), sessions::Error>)
where
    F: AsyncFnOnce(&mut Session) -> Result<T, E>,
{
    let checkpoint = submit(session, draft);
    let result = run(session).await;
    let finished = result.as_ref().is_ok_and(completed);
    let saved = settle(session, checkpoint, finished).await;
    (result, saved)
}

fn submit(session: &mut Session, draft: Option<String>) -> Option<Checkpoint> {
    session.execution.wake = false;
    let conversation = &mut session.conversation;
    let checkpoint = draft.is_none().then(|| Checkpoint {
        length: conversation.history.len(),
        omitted: conversation.omitted.clone(),
        tokens: conversation.last_input_tokens,
    });
    orchestration::append_notices(conversation);
    if let Some(message) = draft {
        retain(session, &message);
    }
    checkpoint
}

pub fn retain(session: &mut Session, message: &str) {
    let user = serde_json::json!({"role":"user","content":message});
    session.conversation.history.push(user);
}

async fn settle(
    session: &mut Session,
    checkpoint: Option<Checkpoint>,
    completed: bool,
) -> Result<(), sessions::Error> {
    for message in chat::take_steering(&session.execution.steering) {
        retain(session, &message);
    }
    let conversation = &mut session.conversation;
    if !completed && let Some(previous) = checkpoint {
        let submitted = conversation
            .history
            .drain(previous.length..)
            .filter(|item| item.get("role").and_then(serde_json::Value::as_str) == Some("user"))
            .collect::<Vec<_>>();
        conversation
            .notice_starts
            .retain(|index| *index < previous.length);
        conversation.omitted = previous.omitted;
        conversation.last_input_tokens = previous.tokens;
        conversation.history.extend(submitted);
    } else {
        conversation.pending_notices.clear();
    }
    save(session).await
}

pub async fn shutdown(session: &mut Session) -> Result<(), Error> {
    let cleanup = workers::shutdown(&mut session.execution.workers).await;
    let saved = capture(session).await;
    let outcome = orchestration::finish(saved, cleanup, Error::Multiple);
    let shutdown = jobs::shutdown(&session.execution.jobs).await;
    orchestration::finish(outcome, shutdown, Error::Multiple)?;
    Ok(())
}

pub fn start<'turn>(
    parent: &'turn orchestration::Parent,
    provider: &'turn provider::Provider,
    conversation: Option<&'turn mut context::Conversation>,
    execution: &Execution,
) -> Turn<'turn> {
    let registry = std::sync::Arc::clone(&execution.jobs);
    let launch = &parent.launch;
    stream(parent, execution, move |channels| async move {
        let Channels {
            delegation,
            progress: report,
            steering: messages,
            updates: sender,
        } = channels;
        let client = &launch.client;
        let port = launch.port;
        let Some(history) = conversation else {
            let directory = launch.handlers.parent();
            chat::review(client, port, provider, &sender, directory).await?;
            return Ok(None);
        };
        let turn = chat::Turn {
            delegation,
            worker_tools: None,
            handlers: Some(&launch.handlers),
            progress: Some(report),
            registry: &registry,
            steering: messages,
        };
        chat::send_with_handlers(client, port, provider, history, &sender, turn)
            .await
            .map(Some)
    })
}

pub fn stream<'turn, F, Task>(
    parent: &'turn orchestration::Parent,
    execution: &Execution,
    run: F,
) -> Turn<'turn>
where
    F: FnOnce(Channels) -> Task,
    Task: std::future::Future<Output = Result<Option<chat::Metrics>, chat::Error>> + Send + 'turn,
{
    let orchestration::Turn {
        delegation,
        actions,
    } = orchestration::turn(parent);
    let (sender, updates) = mpsc::channel(32);
    let steering = execution.steering.clone();
    let messages = steering.clone();
    let metrics = chat::Metrics::default();
    let (report, progress) = watch::channel(metrics);
    let channels = Channels {
        delegation,
        progress: report,
        steering: messages,
        updates: sender,
    };
    let task = run(channels);
    let request = Box::pin(task);
    Turn {
        actions,
        parent,
        progress,
        request,
        steering,
        updates,
    }
}

pub fn steer(turn: &Turn<'_>, message: String) {
    chat::steer(&turn.steering, message);
}

pub fn drain_ready<F>(turn: &mut Turn<'_>, mut emit: F)
where
    F: FnMut(chat::Update),
{
    for _ in 0..turn.updates.len() {
        let Ok(update) = turn.updates.try_recv() else {
            break;
        };
        emit(update);
    }
}

pub async fn close<F>(mut turn: Turn<'_>, mut emit: F)
where
    F: FnMut(chat::Update),
{
    drop(turn.request);
    turn.updates.close();
    while let Some(update) = turn.updates.recv().await {
        emit(update);
    }
    for message in chat::queued(&turn.steering) {
        let event = chat::Update::Steered(message);
        emit(event);
    }
}

pub async fn poll(
    active: Option<&mut Turn<'_>>,
    execution: &mut Execution,
) -> Result<Event, Error> {
    let registry = std::sync::Arc::clone(&execution.jobs);
    let event = tokio::select! {
        notice = jobs::next_notice(&registry) => Event::Job(notice),
        event = advance(active, &mut execution.workers) => event?,
    };
    Ok(event)
}

async fn advance(active: Option<&mut Turn<'_>>, pool: &mut workers::Pool) -> Result<Event, Error> {
    let Some(turn) = active else {
        workers::advance(pool).await?;
        return Ok(Event::WorkersChanged);
    };
    next(turn, pool).await
}

async fn next(turn: &mut Turn<'_>, pool: &mut workers::Pool) -> Result<Event, Error> {
    let event = tokio::select! {
        Some(action) = turn.actions.recv() => {
            orchestration::dispatch(turn.parent, pool, action)?;
            Event::WorkersChanged
        }
        result = workers::advance(pool), if workers::running(pool) > 0 => {
            result?;
            Event::WorkersChanged
        }
        Some(update) = turn.updates.recv() => {
            Event::Update(update)
        }
        Ok(()) = turn.progress.changed() => Event::Progress(turn.progress.borrow_and_update().clone()),
        result = &mut turn.request => Event::Finished(result),
    };
    Ok(event)
}

pub async fn activity(execution: &mut Execution, tools: bool, agents: bool) -> Activity {
    let pool = &mut execution.workers;
    workers::refresh(pool);
    let (worker_jobs, worker_tools) = snapshot::processes(pool).await;
    let processes = jobs::running(&execution.jobs).await;
    let jobs = if tools {
        jobs::outcomes(&execution.jobs).await
    } else {
        collections::BTreeMap::new()
    };
    let workers = if agents {
        snapshot::refresh_jobs(pool).await;
        snapshot::view(pool).collect()
    } else {
        Vec::new()
    };
    Activity {
        agents: workers::active(pool),
        jobs,
        processes,
        worker_jobs,
        worker_tools,
        workers,
    }
}

pub fn stop_workers(execution: &mut Execution) {
    let stopped = workers::cancel_running(&mut execution.workers);
    tracing::debug!(?stopped);
}

pub async fn stop_jobs(execution: &Execution) {
    jobs::stop_all(&execution.jobs).await;
}

pub async fn job_command(
    execution: &Execution,
    policy: &path::Path,
    route: &str,
    arguments: &str,
) -> String {
    let file = Some(policy);
    jobs::dispatch(&execution.jobs, file, route, arguments).await
}

pub async fn answer(
    session: &mut Session,
    provider: &provider::Provider,
    parent: &orchestration::Parent,
    message: String,
) -> Result<(String, chat::Metrics), Error> {
    activate(session).await?;
    let outcome = drive(session, provider, parent, message).await;
    let cleanup = shutdown(session).await;
    orchestration::finish(outcome, cleanup, Error::Multiple)
}

async fn drive(
    session: &mut Session,
    provider: &provider::Provider,
    parent: &orchestration::Parent,
    message: String,
) -> Result<(String, chat::Metrics), Error> {
    let mut draft = Some(message);
    loop {
        let submission = draft.take();
        let (result, saved) = exchange(
            session,
            submission,
            async |state| collect(state, provider, parent).await,
            |_| true,
        )
        .await;
        let response = orchestration::finish(result, saved, Error::Persistence)?;
        while !capture(session).await? {
            let pool = &mut session.execution.workers;
            if workers::running(pool) == 0 {
                return Ok(response);
            }
            workers::advance(pool).await?;
        }
    }
}

async fn collect(
    session: &mut Session,
    provider: &provider::Provider,
    parent: &orchestration::Parent,
) -> Result<(String, chat::Metrics), Error> {
    let pool = &mut session.execution;
    let conversation = &mut session.conversation;
    let mut text = String::new();
    let history = Some(&mut *conversation);
    let mut turn = start(parent, provider, history, pool);
    let metrics = loop {
        match next(&mut turn, &mut pool.workers).await? {
            Event::Update(chat::Update::Text(delta)) => text.push_str(&delta),
            Event::Finished(result) => break result?,
            Event::Job(_) | Event::WorkersChanged | Event::Progress(_) | Event::Update(_) => {}
        }
    };
    close(turn, |update| {
        if let chat::Update::Text(delta) = update {
            text.push_str(&delta);
        }
    })
    .await;
    let metrics = metrics.ok_or(Error::MissingMetrics)?;
    let response = (text, metrics);
    Ok(response)
}
