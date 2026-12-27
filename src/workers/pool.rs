use super::{
    execution,
    model::{
        self, Completion, Error, Launch, Lifecycle, Pool, Preparation, Session, SessionId, State,
        Worker,
    },
    settlement, snapshot,
};
use crate::{
    context,
    events::{self, Event},
    jobs, outcome, roles, sessions,
    steering::{self, Steering},
};
use futures_util::{StreamExt as _, future, stream};
use std::{collections, mem, sync, time};

#[derive(serde::Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Close { id: usize },
    CloseAll,
    List,
    Spawn { message: String, role: String },
    Steer { id: usize, message: String },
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
    let path = sessions::directory(&launch.root, &owner.0).join(format!("{key}.jsonl"));
    let model_name = role.provider.model.clone();
    let cache_key = key.clone();
    let history = context::Conversation {
        journal: sessions::journal(&launch.root, &owner.0, &key),
        cache_key: Some(cache_key),
        history: vec![model::user(&message)],
        ..context::Conversation::default()
    };
    let policy = launch.handlers.with_file_name("agent.scm");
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
    events::emit(&emitter, &Event::SessionStart);
    let registry = jobs::worker(&pool.jobs, &key, emitter);
    let state = execution::begin(&mut pool.tasks, session, &registry, &pending);
    let worker = Worker {
        lifecycle: Lifecycle::Active,
        name,
        model: model_name,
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
            let config = config.clone().map_err(|source| Error::Settings {
                role: role.clone(),
                source,
            })?;
            let launch = launch.clone();
            spawn(pool, launch, role, config, message)
        }
        Action::CloseAll => {
            let ids = close_all(pool);
            Ok(format!("Closed {ids:?}"))
        }
        Action::List => {
            let rows = snapshot::view(pool)
                .map(|worker| worker.arguments)
                .collect::<Vec<_>>();
            let listed = serde_json::to_string(&rows)?;
            Ok(listed)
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
    let queued = message.clone();
    steering::push(&worker.pending, queued);
    worker.assignment = message;
    let worker = execution::resume(&mut pool.tasks, worker);
    pool.entries.insert(id, worker);
    Ok(())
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
            model::drain(&mut worker);
        }
        let messages = steering::take(&worker.pending);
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
        result = outcome::finish(result, settled, Error::Multiple);
    }
    result
}

pub async fn shutdown(pool: &mut Pool) -> Result<(), Error> {
    let mut result = retire(pool);
    for (id, policy, mut messages) in mem::take(&mut pool.retired) {
        let rejected = settlement::reject(id, &policy, &mut messages, &mut pool.notices).await;
        pool.notices.append(&mut messages);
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
                state,
                ..
            } = worker;
            let State::Running(running) = state else {
                jobs::wait_for_wake(&worker.registry).await;
                return Some(id);
            };
            tokio::select! {
                Some(update) = running.updates.recv() => model::apply(tools, output, update),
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
                let worker=execution::resume(&mut pool.tasks,worker);
                pool.entries.insert(id,worker);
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
        model::drain(worker);
    }
}

pub fn pending(pool: &Pool) -> bool {
    !pool.notices.is_empty()
}

pub fn take(pool: &mut Pool) -> Option<String> {
    pool.notices.pop_front()
}
