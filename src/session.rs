use crate::{
    agent, chat, context,
    events::{self, Bus},
    identity, jobs, operation, orchestration, outcome, provider, runtime, sessions,
    steering::{self, Steering},
    tool_log,
    workers::{model, pool as workers, snapshot},
};
use futures_util::future;
use std::{collections, path, time};
use tokio::sync::{mpsc, watch};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Agent(#[from] agent::Error),
    #[error(transparent)]
    Chat(#[from] chat::Error),
    #[error(transparent)]
    Cleanup(#[from] jobs::ShutdownError),
    #[error(transparent)]
    Events(#[from] events::Error),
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
    Worker(#[from] model::Error),
}

enum NoticeState {
    Idle,
    Ready,
    Unsaved,
}

pub struct Execution {
    changes: watch::Receiver<usize>,
    notices: NoticeState,
    steering: Steering,
    workers: model::Pool,
}

pub struct Session {
    pub conversation: context::Conversation,
    pub execution: Execution,
    pub id: String,
    pub project: String,
    pub root: path::PathBuf,
}

pub struct Checkpoint {
    committed: usize,
    compaction: Option<context::Compaction>,
    length: usize,
    notice_starts: collections::BTreeSet<usize>,
    omitted: collections::BTreeSet<usize>,
    parent: Option<String>,
    tokens: Option<u32>,
}

#[derive(Clone, Copy)]
pub enum Transition {
    New,
    Switch,
}

pub enum Event {
    Finished(Result<chat::Reply, chat::Error>),
    Job(jobs::Notice),
    JobsChanged,
    Progress(chat::Metrics),
    Update(chat::Update),
    WorkersChanged,
}

type Request<'turn> = future::BoxFuture<'turn, Result<chat::Reply, chat::Error>>;

pub struct Channels {
    pub delegation: Option<runtime::Delegation>,
    pub progress: watch::Sender<chat::Metrics>,
    pub steering: Steering,
    pub updates: mpsc::Sender<chat::Update>,
}

pub struct Turn<'turn> {
    actions: mpsc::Receiver<runtime::Action>,
    parent: &'turn orchestration::Parent,
    progress: watch::Receiver<chat::Metrics>,
    request: Request<'turn>,
    steering: Steering,
    updates: mpsc::Receiver<chat::Update>,
}

pub struct Activity {
    pub agents: usize,
    pub jobs: std::sync::Arc<operation::Calls>,
    pub processes: usize,
    pub worker_calls: Vec<tool_log::Worker>,
    pub worker_jobs: usize,
    pub worker_tools: usize,
    pub workers: Vec<tool_log::Snapshot>,
}

fn notice_state(pending: bool) -> NoticeState {
    if pending {
        NoticeState::Ready
    } else {
        NoticeState::Idle
    }
}

#[must_use]
pub fn execution(wake: bool) -> Execution {
    let workers = model::Pool::default();
    Execution {
        changes: jobs::subscribe(&workers.jobs),
        notices: notice_state(wake),
        steering: Steering::default(),
        workers,
    }
}

fn attach_jobs(execution: &mut Execution, registry: &jobs::Registry) {
    execution.changes = jobs::subscribe(registry);
    execution.workers.jobs = std::sync::Arc::clone(registry);
}

pub fn retire(active: &mut Execution) -> Result<Execution, Error> {
    workers::retire(&mut active.workers)?;
    let mut foreground = execution(false);
    attach_jobs(&mut foreground, &active.workers.jobs);
    Ok(foreground)
}

fn attach(
    root: &path::Path,
    project: &str,
    conversation: &mut context::Conversation,
) -> Result<String, Error> {
    let id = match &conversation.journal.target {
        Some(location) => location.id.clone(),
        None => identity::create().map_err(sessions::Error::from)?,
    };
    let location =
        (!crate::config::options().no_session).then(|| sessions::target(root, project, &id));
    conversation.journal.target = location;
    Ok(id)
}

pub fn new(
    root: path::PathBuf,
    project: String,
    mut conversation: context::Conversation,
) -> Result<Session, Error> {
    let wake = !conversation.pending_notices.is_empty();
    let execution = execution(wake);
    let session = Session {
        id: attach(&root, &project, &mut conversation)?,
        root,
        project,
        conversation,
        execution,
    };
    Ok(session)
}

fn identify(execution: &mut Execution, bus: Option<Bus>, id: &str, name: &str) {
    let agent = name.to_owned();
    let session = id.to_owned();
    let queue = execution.steering.clone();
    let emitter = events::emitter(bus, agent, session, queue);
    execution.workers.jobs = jobs::main(&execution.workers.jobs, emitter);
}

fn emit(execution: &Execution, event: &events::Event) {
    let emitter = jobs::emitter(&execution.workers.jobs);
    events::emit(emitter, event);
}

pub fn connect(
    session: &mut Session,
    bus: Bus,
    role: Option<&crate::roles::Role>,
    reason: events::StartReason,
) {
    let connected = Some(bus);
    let name = role.map_or("main", |named| named.name.as_str());
    identify(&mut session.execution, connected, &session.id, name);
    emit(&session.execution, &events::Event::SessionStart { reason });
}

pub fn emit_settled(execution: &Execution, origin: events::TurnOrigin, outcome: events::Outcome) {
    emit(execution, &events::Event::AgentSettled { origin, outcome });
}

pub fn emit_prompt(execution: &Execution, opened: bool, kind: events::PromptKind) {
    let event = if opened {
        events::Event::PromptOpened { kind }
    } else {
        events::Event::PromptClosed { kind }
    };
    emit(execution, &event);
}

#[must_use]
pub fn stop_workers_ready(execution: &Execution) -> Option<u32> {
    let pool = &execution.workers;
    if !pool.policies.is_empty() || workers::pending(pool) {
        return None;
    }
    let active = model::active_count(pool);
    Some(active)
}

pub fn command(execution: &Execution, name: &str, arguments: &str) {
    let event = events::Event::Command {
        arguments: arguments.to_owned(),
        command: name.to_owned(),
    };
    emit(execution, &event);
}

pub fn select_model(
    execution: &Execution,
    previous: &provider::Provider,
    provider: &provider::Provider,
    context: std::num::NonZeroU32,
) {
    let emitter = jobs::emitter(&execution.workers.jobs);
    let prior = Some(previous);
    events::update_model(emitter, prior, provider, context);
}

pub async fn activate(session: &mut Session) -> Result<(), Error> {
    let key = session
        .conversation
        .cache_key
        .get_or_insert_with(|| format!("pank-{}", session.id));
    if key.trim().is_empty() {
        let invalid = Error::Worker(model::Error::Owner);
        return Err(invalid);
    }
    workers::select(&mut session.execution.workers, &session.id).await?;
    Ok(())
}

pub async fn save(session: &mut Session) -> Result<(), sessions::Error> {
    record_jobs(session).await?;
    checkpoint(
        &session.root,
        &session.project,
        &session.id,
        &mut session.conversation,
    )
    .await
}

async fn record_jobs(session: &mut Session) -> Result<bool, sessions::Error> {
    let registry = registry(&session.execution);
    chat::record_jobs(&registry, &mut session.conversation).await
}

async fn persist_jobs(session: &mut Session) -> Result<(), sessions::Error> {
    if record_jobs(session).await? {
        save(session).await?;
    }
    Ok(())
}

pub async fn checkpoint(
    root: &path::Path,
    project: &str,
    id: &str,
    conversation: &mut context::Conversation,
) -> Result<(), sessions::Error> {
    if !crate::config::options().no_session {
        let location = sessions::target(root, project, id);
        conversation.journal.target = Some(location);
        sessions::flush(conversation, false).await?;
        mark_saved(conversation, id);
    }
    Ok(())
}

fn mark_saved(conversation: &mut context::Conversation, id: &str) {
    if !conversation.history.is_empty() {
        let saved = id.to_owned();
        conversation.saved_id = Some(saved);
    }
}

pub fn collect_notices(session: &mut Session) -> bool {
    let pool = &mut session.execution.workers;
    if workers::pending(pool) {
        while let Some(notice) = workers::take(pool) {
            session.conversation.pending_notices.push(notice);
        }
        session.execution.notices = NoticeState::Unsaved;
    }
    matches!(session.execution.notices, NoticeState::Unsaved)
}

pub async fn acknowledge_notices(execution: &mut Execution) -> bool {
    if matches!(execution.notices, NoticeState::Unsaved) {
        execution.notices = NoticeState::Ready;
    }
    matches!(execution.notices, NoticeState::Ready) || jobs::wake(&execution.workers.jobs).await
}

pub async fn capture(session: &mut Session) -> Result<bool, Error> {
    if collect_notices(session) {
        save(session).await?;
    }
    let pending = acknowledge_notices(&mut session.execution).await;
    Ok(pending)
}

pub async fn replace(
    session: &mut Session,
    mut conversation: context::Conversation,
    transition: Transition,
) -> Result<(), Error> {
    let current = &session.conversation.journal;
    let same = current.target.is_some()
        && current.target == conversation.journal.target
        && current.revision == conversation.journal.revision;
    persist_jobs(session).await?;
    finish_workers(session).await?;
    if same {
        conversation
            .journal
            .revision
            .clone_from(&session.conversation.journal.revision);
    }
    let pending = !conversation.pending_notices.is_empty();
    let mut execution = execution(pending);
    attach_jobs(&mut execution, &session.execution.workers.jobs);
    let mut replacement = Session {
        id: attach(&session.root, &session.project, &mut conversation)?,
        root: session.root.clone(),
        project: session.project.clone(),
        conversation,
        execution,
    };
    let emitter = jobs::emitter(&session.execution.workers.jobs);
    let bus = events::bus(emitter);
    let name = events::agent(emitter);
    identify(&mut replacement.execution, bus, &replacement.id, name);
    activate(&mut replacement).await?;
    emit(&session.execution, &events::Event::SessionEnd);
    let reason = match transition {
        Transition::New => events::StartReason::New,
        Transition::Switch => events::StartReason::Resume,
    };
    emit(
        &replacement.execution,
        &events::Event::SessionStart { reason },
    );
    *session = replacement;
    Ok(())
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
    let outcome = result.as_ref().map_or(events::Outcome::Error, |reply| {
        if completed(reply) {
            events::Outcome::Done
        } else {
            events::Outcome::Cancelled
        }
    });
    if let Err(error) = sessions::complete(&mut session.conversation).await {
        settle(session, checkpoint, outcome);
        return (result, Err(error));
    }
    settle(session, checkpoint, outcome);
    let saved = save(session).await;
    (result, saved)
}

pub fn submit(session: &mut Session, draft: Option<String>) -> Option<Checkpoint> {
    session.execution.notices = NoticeState::Idle;
    let conversation = &mut session.conversation;
    let checkpoint = draft.is_none().then(|| Checkpoint {
        committed: conversation.journal.length,
        compaction: conversation.compaction.clone(),
        length: conversation.history.len(),
        parent: conversation.journal.tip.clone(),
        notice_starts: conversation.notice_starts.clone(),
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

fn rollback(conversation: &context::Conversation, start: usize, outcome: events::Outcome) -> bool {
    match outcome {
        events::Outcome::Done => false,
        events::Outcome::Cancelled => true,
        events::Outcome::Error => !conversation.history.iter().skip(start).any(|item| {
            item.get("role").and_then(serde_json::Value::as_str) == Some("assistant")
                && item
                    .get("content")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|text| !text.is_empty())
        }),
    }
}

pub fn settle(session: &mut Session, checkpoint: Option<Checkpoint>, outcome: events::Outcome) {
    for message in steering::take(&session.execution.steering) {
        retain(session, &message);
    }
    let conversation = &mut session.conversation;
    conversation.compact = None;
    if outcome != events::Outcome::Done {
        sessions::finish_pending(conversation, "cancelled");
    }
    if let Some(previous) = checkpoint
        && rollback(conversation, previous.length, outcome)
    {
        let submitted = conversation
            .history
            .drain(previous.length..)
            .filter(|item| item.get("role").and_then(serde_json::Value::as_str) == Some("user"))
            .collect::<Vec<_>>();
        conversation.compaction = previous.compaction;
        conversation.notice_starts = previous.notice_starts;
        let journal = &mut conversation.journal;
        journal.records.retain(|index, _| *index < previous.length);
        journal.length = previous.committed;
        journal.tip = previous
            .parent
            .or_else(|| journal.revision.is_some().then(|| session.id.clone()));
        conversation.omitted = previous.omitted;
        conversation.last_input_tokens = previous.tokens;
        conversation.history.extend(submitted);
    } else {
        conversation.pending_notices.clear();
    }
}

pub async fn finish_workers(session: &mut Session) -> Result<(), Error> {
    let cleanup = workers::shutdown(&mut session.execution.workers).await;
    let saved = capture(session).await;
    outcome::finish(saved, cleanup, Error::Multiple)?;
    if matches!(session.execution.notices, NoticeState::Idle)
        && !session.conversation.pending_notices.is_empty()
    {
        save(session).await?;
    }
    Ok(())
}

pub async fn shutdown(session: &mut Session) -> Result<(), Error> {
    crate::javascript::close(&session.conversation.scripts).await;
    let finished = finish_workers(session).await;
    let shutdown = jobs::shutdown(&session.execution.workers.jobs).await;
    let persisted = persist_jobs(session).await;
    let closed = agent::close(&mut session.conversation)
        .await
        .map_err(Error::Agent);
    let released = outcome::finish(closed, persisted, Error::Multiple);
    let recorded = outcome::finish(finished, released, Error::Multiple);
    let stopped = outcome::finish(recorded, shutdown, Error::Multiple);
    emit(&session.execution, &events::Event::SessionEnd);
    let emitter = jobs::emitter(&session.execution.workers.jobs);
    let settled = events::settle(emitter).await;
    outcome::finish(stopped, settled, Error::Multiple)?;
    Ok(())
}

pub fn start<'turn>(
    parent: &'turn orchestration::Parent,
    provider: &'turn provider::Provider,
    history: &'turn mut context::Conversation,
    execution: &Execution,
    origin: events::TurnOrigin,
) -> Turn<'turn> {
    let registry = std::sync::Arc::clone(&execution.workers.jobs);
    stream(parent, execution, move |channels| async move {
        execute(parent, provider, history, &registry, origin, channels).await
    })
}

pub async fn execute(
    parent: &orchestration::Parent,
    provider: &provider::Provider,
    history: &mut context::Conversation,
    registry: &jobs::Registry,
    origin: events::TurnOrigin,
    channels: Channels,
) -> Result<chat::Reply, chat::Error> {
    let launch = &parent.launch;
    let Channels {
        delegation,
        progress: report,
        steering: messages,
        updates: sender,
    } = channels;
    let client = &launch.client;
    let port = launch.port;
    let agent = match &parent.tools {
        Some(tools) => chat::Agent::Standalone(tools),
        None => chat::Agent::Main(delegation),
    };
    let turn = chat::Turn {
        agent,
        context: parent.context,
        refresh_min_tokens: launch.refresh_min_tokens,
        handlers: Some(&launch.handlers),
        origin,
        progress: Some(report),
        registry,
        steering: messages,
    };
    let policy = chat::Policy {
        response_timeout: launch.response_timeout,
        resume: launch.resume_after_limit,
        retries: launch.request_retries,
        strategy: launch.edit_strategy,
    };
    chat::run_turn(client, port, provider, history, &sender, turn, policy).await
}

pub fn stream<'turn, F, Task>(
    parent: &'turn orchestration::Parent,
    execution: &Execution,
    run: F,
) -> Turn<'turn>
where
    F: FnOnce(Channels) -> Task,
    Task: std::future::Future<Output = Result<chat::Reply, chat::Error>> + Send + 'turn,
{
    let (turn, ()) = connect_turn(parent, execution, |channels| (run(channels), ()));
    turn
}

pub fn connect_turn<'turn, F, Task, T>(
    parent: &'turn orchestration::Parent,
    execution: &Execution,
    run: F,
) -> (Turn<'turn>, T)
where
    F: FnOnce(Channels) -> (Task, T),
    Task: std::future::Future<Output = Result<chat::Reply, chat::Error>> + Send + 'turn,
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
    let (task, owner) = run(channels);
    let request = Box::pin(task);
    let turn = Turn {
        actions,
        parent,
        progress,
        request,
        steering,
        updates,
    };
    (turn, owner)
}

pub fn steer(turn: &Turn<'_>, message: String) {
    steering::push(&turn.steering, message);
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
    for message in steering::queued(&turn.steering) {
        let event = chat::Update::Steered(message);
        emit(event);
    }
}

pub async fn poll(
    active: Option<&mut Turn<'_>>,
    execution: &mut Execution,
) -> Result<Event, Error> {
    let registry = registry(execution);
    let event = tokio::select! {
        notice = jobs::next_notice(&registry) => Event::Job(notice),
        Ok(()) = execution.changes.changed() => Event::JobsChanged,
        event = advance(active, &mut execution.workers) => event?,
    };
    Ok(event)
}

async fn advance(active: Option<&mut Turn<'_>>, pool: &mut model::Pool) -> Result<Event, Error> {
    let Some(turn) = active else {
        workers::advance(pool).await?;
        return Ok(Event::WorkersChanged);
    };
    next(turn, pool).await
}

async fn next(turn: &mut Turn<'_>, pool: &mut model::Pool) -> Result<Event, Error> {
    let event = tokio::select! {
        Some(action) = turn.actions.recv() => {
            orchestration::dispatch(turn.parent, pool, action)?;
            Event::WorkersChanged
        }
        result = workers::advance(pool) => {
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

pub fn listener_errors(execution: &Execution) -> Vec<String> {
    let emitter = jobs::emitter(&execution.workers.jobs);
    let view = crate::events::listener_view(emitter);
    crate::listeners::registry::errors(&view)
}

pub fn registry(execution: &Execution) -> jobs::Registry {
    std::sync::Arc::clone(&execution.workers.jobs)
}

pub async fn job_snapshot(execution: &Execution) -> jobs::Snapshot<'_> {
    jobs::snapshot(&execution.workers.jobs).await
}

pub async fn activity(execution: &mut Execution, agents: bool) -> Activity {
    let snapshot = job_snapshot(execution).await;
    let (processes, worker_jobs) = jobs::counts(&snapshot);
    let jobs = jobs::operations(&snapshot);
    drop(snapshot);
    let pool = &mut execution.workers;
    workers::refresh(pool);
    let worker_tools = snapshot::running_tools(pool);
    snapshot::refresh_jobs(pool).await;
    let worker_calls = snapshot::calls(pool);
    let workers = if agents {
        snapshot::view(pool).collect()
    } else {
        Vec::new()
    };
    Activity {
        agents: workers::active(pool),
        jobs,
        processes,
        worker_calls,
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
    jobs::stop_all(&execution.workers.jobs).await;
}

pub async fn job_command(
    execution: &Execution,
    policy: &path::Path,
    route: &str,
    arguments: &str,
) -> String {
    let file = Some(policy);
    jobs::dispatch(&execution.workers.jobs, file, route, arguments).await
}

pub async fn answer(
    session: &mut Session,
    provider: &provider::Provider,
    parent: &orchestration::Parent,
    message: String,
) -> Result<(String, chat::Metrics), Error> {
    activate(session).await?;
    let response = drive(session, provider, parent, message).await;
    let cleanup = shutdown(session).await;
    outcome::finish(response, cleanup, Error::Multiple)
}

async fn check_jobs(registry: &jobs::Registry) -> Result<(), Error> {
    let errors = jobs::take_worker_failures(registry).await;
    if errors.is_empty() {
        Ok(())
    } else {
        let message = errors.join("; ");
        let failure = jobs::ShutdownError::Delivery(message);
        let error = Error::Cleanup(failure);
        Err(error)
    }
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
        let origin = if submission.is_some() {
            events::TurnOrigin::User
        } else {
            events::TurnOrigin::WorkerNotice
        };
        let (result, saved) = exchange(
            session,
            submission,
            async |state| collect(state, provider, parent, origin).await,
            |_| true,
        )
        .await;
        let response = outcome::finish(result, saved, Error::Persistence)?;
        while !capture(session).await? {
            let pool = &session.execution.workers;
            check_jobs(&pool.jobs).await?;
            if workers::running(pool) == 0 && !jobs::busy(&pool.jobs).await {
                emit_settled(&session.execution, origin, events::Outcome::Done);
                return Ok(response);
            }
            poll(None, &mut session.execution).await?;
        }
    }
}

async fn collect(
    session: &mut Session,
    provider: &provider::Provider,
    parent: &orchestration::Parent,
    origin: events::TurnOrigin,
) -> Result<(String, chat::Metrics), Error> {
    let pool = &mut session.execution;
    let conversation = &mut session.conversation;
    let mut turn = start(parent, provider, conversation, pool, origin);
    let reply = loop {
        match next(&mut turn, &mut pool.workers).await? {
            Event::Finished(result) => break result?,
            Event::Job(_)
            | Event::JobsChanged
            | Event::WorkersChanged
            | Event::Progress(_)
            | Event::Update(_) => {}
        }
    };
    close(turn, drop).await;
    let response = (reply.text, reply.metrics);
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::{Session, events, execution, settle, submit};

    #[test]
    fn notice_failure_retains_the_stream_once_but_cancel_rolls_back() {
        let mut state = Session {
            conversation: crate::context::Conversation::default(),
            execution: execution(false),
            id: String::new(),
            project: String::new(),
            root: std::path::PathBuf::new(),
        };
        let partial = serde_json::json!({"role":"assistant","content":"unfinished"});
        for outcome in [events::Outcome::Error, events::Outcome::Cancelled] {
            let checkpoint = submit(&mut state, None);
            let delta = partial.clone();
            state.conversation.history.push(delta);
            settle(&mut state, checkpoint, outcome);
            let expected = std::slice::from_ref(&partial);
            assert_eq!(state.conversation.history, expected);
        }
    }
}
