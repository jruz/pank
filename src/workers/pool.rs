use super::{
    execution, lifecycle,
    model::{
        self, Completion, Error, Launch, Lifecycle, Pool, Preparation, Session, SessionId, State,
        Worker,
    },
    settlement, snapshot,
};
use crate::{
    context,
    delegation::{self, Action, Message},
    events::{self, Event},
    identity, jobs, outcome, roles, sessions,
    steering::{self, Steering},
    tool_log,
};
use futures_util::{StreamExt as _, future, stream};
use std::{collections, io, mem, path, sync};

pub fn roster(pool: &Pool) -> Vec<serde_json::Value> {
    snapshot::view(pool)
        .map(|worker| crate::tool_log::worker_json(&worker))
        .collect()
}

pub fn dispatch(
    pool: &mut Pool,
    launch: &Launch,
    roles: &roles::Roles,
    action: Action,
) -> Result<String, Error> {
    match action {
        Action::Spawn { role, message, cwd } => {
            let role = delegation::role(role);
            let config = roles::select(roles, &role).map_err(|source| Error::Settings {
                role: role.clone(),
                source,
            })?;
            let launch = launch.clone();
            spawn(pool, launch, config, message, cwd)
        }
        Action::CloseAll => {
            let ids = close_all(pool);
            Ok(format!("Closed {ids:?}"))
        }
        Action::List => {
            let rows = roster(pool);
            let listed = serde_json::to_string(&rows)?;
            Ok(listed)
        }
        Action::Steer { id, message } => {
            let (number, worker) = take_child(pool, &id)?;
            let role = worker.name.clone();
            let message = delegation::text(message);
            steering::push(&worker.pending, message);
            let worker = resume(pool, worker);
            pool.entries.insert(number, worker);
            let key = delegation::key(&id).to_owned();
            model::notify(pool, &key, &role, events::WorkerState::Resumed);
            Ok(key)
        }
        Action::Close { id } => {
            let (_, worker) = take_child(pool, &id)?;
            let role = worker.name.clone();
            release_settled(pool, worker);
            let key = delegation::key(&id).to_owned();
            model::notify(pool, &key, &role, events::WorkerState::Closed);
            Ok(key)
        }
    }
}

fn spawn(
    pool: &mut Pool,
    launch: Launch,
    role: roles::Role,
    message: Message,
    cwd: path::PathBuf,
) -> Result<String, Error> {
    let message = delegation::text(message);
    let name = role.name.clone();
    let owner = pool.owner.as_ref().ok_or(Error::Owner)?;
    let project = cwd
        .to_str()
        .ok_or_else(|| io::Error::other("expected a UTF-8 path"))?;
    let id = pool.last_id + 1;
    let key = identity::create().map_err(sessions::Error::Random)?;
    let mut journal = if crate::config::options().no_session {
        sessions::Journal::default()
    } else {
        sessions::journal(&launch.root, project, &key)
    };
    let source = owner.0.clone();
    journal.source = Some(source);
    let model_name = role.provider.model.clone();
    let window = role.context;
    let cache_key = key.clone();
    let history = context::Conversation {
        experiment: launch.experiment.clone(),
        journal,
        cache_key: Some(cache_key),
        history: vec![model::user(&message)],
        ..context::Conversation::default()
    };
    let policy = launch.handlers.with_file_name("agent.gleam");
    let session = Box::new(Session {
        id,
        history,
        role,
        launch,
        preparation: Preparation::Assigned,
    });
    let pending = Steering::default();
    let parent = jobs::emitter(&pool.jobs);
    let bus = events::bus(parent);
    let agent = name.clone();
    let session_key = key.clone();
    let queue = pending.clone();
    let emitter = events::emitter(bus, agent, session_key, queue);
    events::emit(
        &emitter,
        &Event::SessionStart {
            reason: events::StartReason::Startup,
        },
    );
    let workspace = Some(cwd);
    let registry = jobs::worker_in(&pool.jobs, &key, emitter, workspace);
    let state = execution::begin(&mut pool.tasks, session, &registry, &pending);
    let role_name = name.clone();
    let worker = Worker {
        waiters: Vec::new(),
        lifecycle: Lifecycle::Active,
        name,
        model: model_name,
        window,
        pending,
        policy,
        registry,
        session: key.clone(),
        state,
        tools: sync::Arc::default(),
        output: String::new(),
        delay: None,
        assignment: message,
        tokens: None,
    };
    pool.last_id = id;
    pool.entries.insert(id, worker);
    model::notify(pool, &key, &role_name, events::WorkerState::Spawned);
    Ok(key)
}

pub fn wait(pool: &mut Pool, id: &delegation::Target, reply: model::Waiter) {
    let child = child_number(pool, id);
    let worker = child.and_then(|number| pool.entries.get_mut(&number));
    let Some(worker) = worker else {
        let key = delegation::key(id).to_owned();
        let error = Error::Missing(key);
        let result = Err(format!("Tool failed: {error}"));
        let delivery = reply.send(result);
        drop(delivery);
        return;
    };
    worker.waiters.retain(|pending| !pending.is_closed());
    worker.waiters.push(reply);
    settlement::answer_waiters(worker);
}

fn child_number(pool: &Pool, id: &delegation::Target) -> Option<usize> {
    let session = delegation::key(id);
    pool.entries.iter().find_map(|(&number, worker)| {
        (worker.session == session && matches!(worker.lifecycle, Lifecycle::Active))
            .then_some(number)
    })
}

fn take_child(pool: &mut Pool, id: &delegation::Target) -> Result<(usize, Worker), Error> {
    let session = delegation::key(id);
    child_number(pool, id)
        .and_then(|index| pool.entries.remove_entry(&index))
        .ok_or_else(|| {
            let key = session.to_owned();
            Error::Missing(key)
        })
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
    let cancelled = pool
        .entries
        .extract_if(.., |_, worker| matches!(&worker.state, State::Running(running) if !running.task.is_finished()))
        .collect::<Vec<_>>();
    let count = cancelled.len();
    let mut ids = Vec::with_capacity(count);
    for (id, worker) in cancelled {
        ids.push(id);
        model::notify(
            pool,
            &worker.session,
            &worker.name,
            events::WorkerState::Cancelled,
        );
    }
    ids
}

fn settle_release(pool: &Pool, registry: jobs::Registry, settled: Result<(), Error>) {
    let release = Box::pin(async move {
        let released = jobs::release(&registry).await;
        let emitter = jobs::emitter(&registry);
        events::emit(emitter, &Event::SessionEnd);
        outcome::finish(settled, released, Error::Multiple)?;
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
        let session = worker.session.clone();
        let role = worker.name.clone();
        release_settled(pool, worker);
        model::notify(pool, &session, &role, events::WorkerState::Closed);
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
            model::drain(&mut worker);
        }
        pool.retired.push(model::Retired {
            messages: steering::take(&worker.pending),
            policy: worker.policy.clone(),
            role: worker.name.clone(),
            session: worker.session.clone(),
        });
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
        result = outcome::finish(result, settled, Error::Multiple);
    }
    result
}

pub async fn shutdown(pool: &mut Pool) -> Result<(), Error> {
    let mut result = retire(pool);
    for mut retired in mem::take(&mut pool.retired) {
        let rejected = settlement::reject(&mut retired, &mut pool.notices).await;
        pool.notices.append(&mut retired.messages);
        result = outcome::finish(result, rejected, Error::Multiple);
    }
    while running(pool) > 0 {
        let next = advance(pool).await;
        result = outcome::finish(result, next, Error::Multiple);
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

async fn progress(entries: &mut collections::BTreeMap<usize, Worker>) -> Option<usize> {
    let mut events = entries
        .iter_mut()
        .map(|(&id, worker)| async move {
            let Worker {
                tools,
                output,
                delay,
                state,
                ..
            } = worker;
            let State::Running(running) = state else {
                jobs::wait_for_wake(&worker.registry).await;
                return Some(id);
            };
            tokio::select! {
                Some(update) = running.updates.recv() => model::apply(tools, output, delay, update),
                Ok(()) = running.progress.changed() => (),
                else => future::pending().await,
            }
            None
        })
        .collect::<stream::FuturesUnordered<_>>();
    match events.next().await {
        Some(id) => id,
        None => future::pending().await,
    }
}

pub async fn advance(pool: &mut Pool) -> Result<(), Error> {
    let completed = tokio::select! {
        ready = progress(&mut pool.entries) => {
            if let Some(id)=ready && let Some(worker)=pool.entries.remove(&id){
                let session = worker.session.clone();
                let role = worker.name.clone();
                let worker=resume(pool,worker);
                pool.entries.insert(id,worker);
                model::notify(pool, &session, &role, events::WorkerState::Resumed);
            }
            return Ok(());
        },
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

fn resume(pool: &mut Pool, mut worker: Worker) -> Worker {
    if let State::Settled(finished) = worker.state {
        worker.state = execution::begin(
            &mut pool.tasks,
            finished.session,
            &worker.registry,
            &worker.pending,
        );
        worker.output.clear();
        worker.delay = None;
    }
    worker
}

fn complete(pool: &mut Pool, done: Completion) -> Result<(), Error> {
    let id = done.session.id;
    match pool.entries.remove(&id) {
        Some(worker) => complete_worker(pool, worker, done),
        None => {
            let settled = lifecycle::finish(done.turn, lifecycle::Delivery::Detached);
            settle_release(pool, done.registry, settled);
            Ok(())
        }
    }
}

fn complete_worker(pool: &mut Pool, mut worker: Worker, done: Completion) -> Result<(), Error> {
    let id = done.session.id;
    finish_output(&mut worker, &done.turn);
    let queued = steering::waiting(&worker.pending);
    let transition = lifecycle::transition(&worker.lifecycle, queued, &done.turn);
    apply_transition(pool, &mut worker, done.session, &done.turn, transition);
    match worker.lifecycle {
        Lifecycle::Active => {
            pool.entries.insert(id, worker);
        }
        Lifecycle::Retiring => release_settled(pool, worker),
    }
    lifecycle::finish(done.turn, lifecycle::Delivery::Reported)
}

fn apply_transition(
    pool: &mut Pool,
    worker: &mut Worker,
    session: Box<Session>,
    turn: &model::TurnResult,
    transition: lifecycle::Transition,
) {
    let resuming = matches!(transition.next, lifecycle::Next::Resume);
    let report = settlement::settle(worker, turn, resuming);
    let settlement = sync::Arc::new(report);
    let notice = sync::Arc::clone(&settlement);
    let delivery = settlement::delivery(worker, notice);
    pool.policies.push(delivery);
    match transition.next {
        lifecycle::Next::Resume => {
            worker.state =
                execution::begin(&mut pool.tasks, session, &worker.registry, &worker.pending);
            worker.output.clear();
            worker.delay = None;
        }
        lifecycle::Next::Settle(destination) => {
            let finished = model::Finished {
                destination,
                settlement,
                session,
            };
            worker.state = State::Settled(finished);
            settlement::answer_waiters(worker);
        }
    }
    model::notify(pool, &worker.session, &worker.name, transition.event);
    if resuming {
        model::notify(
            pool,
            &worker.session,
            &worker.name,
            events::WorkerState::Resumed,
        );
    }
}

fn finish_output(worker: &mut Worker, turn: &model::TurnResult) {
    model::drain(worker);
    if tool_log::running(&worker.tools) > 0 {
        let tools = sync::Arc::make_mut(&mut worker.tools);
        tool_log::cancel(tools, "Cancelled");
    }
    if let Ok(reply) = &turn.result {
        worker.tokens = reply
            .metrics
            .usage
            .as_ref()
            .and_then(crate::requests::input);
        worker.output.clone_from(&reply.text);
    } else {
        worker.output.clear();
    }
}

pub fn refresh(pool: &mut Pool) {
    for worker in pool.entries.values_mut() {
        model::drain(worker);
    }
}

pub fn pending(pool: &Pool) -> bool {
    !pool.notices.is_empty()
}

pub fn take(pool: &mut Pool) -> Option<String> {
    pool.notices.pop_front()
}
