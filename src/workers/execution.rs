use super::pool;
use crate::{chat, instructions, jobs, sessions};
use std::sync;
use tokio::{
    runtime,
    sync::{mpsc, watch},
    task,
};

async fn prepare(session: &mut pool::Session) -> Result<(), pool::Error> {
    sessions::flush(&mut session.history, false).await?;
    if matches!(session.preparation, pool::Preparation::Assigned) {
        let snapshot =
            instructions::load(&session.role.profile, &session.launch.instructions).await?;
        session.history.instructions = snapshot;
        session.preparation = pool::Preparation::Prepared;
    }
    Ok(())
}

async fn execute(
    mut session: Box<pool::Session>,
    registry: jobs::Registry,
    sender: mpsc::Sender<chat::Update>,
    progress: watch::Sender<chat::Metrics>,
    steering: chat::Steering,
) -> pool::Completion {
    if let Err(error) = prepare(&mut session).await {
        let (result, save) = if let pool::Error::Save(failure) = error {
            (Err(pool::Error::NotStarted), Err(failure))
        } else {
            (Err(error), Ok(()))
        };
        return pool::Completion {
            cleanup: Ok(()),
            registry,
            session,
            result,
            save,
        };
    }
    let launch = &session.launch;
    let role = &session.role;
    let history = &mut session.history;
    let updates = progress.clone();
    let turn = chat::Turn {
        delegation: None,
        worker_tools: Some(&role.tools),
        handlers: Some(&launch.handlers),
        progress: Some(updates),
        registry: &registry,
        steering,
    };
    let previous = history.last_input_tokens;
    let request = chat::run_turn(
        &launch.client,
        launch.port,
        &role.provider,
        history,
        &sender,
        turn,
    );
    let result = run_request(request, &sender).await;
    drop(sender);
    let failures = jobs::take_worker_failures(&registry).await;
    let cleanup = if failures.is_empty() {
        Ok(())
    } else {
        let reason = failures.join("; ");
        let failure = jobs::ShutdownError::Delivery(reason);
        Err(failure)
    };
    history.last_input_tokens = progress
        .borrow()
        .usage
        .as_ref()
        .map(|usage| usage.input_tokens)
        .or(previous);
    let pending = sessions::complete(history).await;
    sessions::finish_pending(history, "cancelled");
    let save = match pending {
        Ok(()) => sessions::flush(history, false).await,
        Err(error) => Err(error),
    };
    pool::Completion {
        cleanup,
        registry,
        result,
        save,
        session,
    }
}

async fn run_request(
    request: impl Future<Output = Result<chat::Reply, chat::Error>>,
    sender: &mpsc::Sender<chat::Update>,
) -> Result<chat::Reply, pool::Error> {
    let metrics = tokio::select! {
        value = request => value,
        () = sender.closed() => Err(chat::Error::Interrupted),
    }?;
    Ok(metrics)
}

pub fn begin(
    tasks: &mut task::JoinSet<pool::Completion>,
    mut session: Box<pool::Session>,
    registry: &jobs::Registry,
    pending: &chat::Steering,
) -> pool::State {
    let queued = chat::take_steering(pending)
        .into_iter()
        .map(|message| pool::user(&message));
    session.history.history.extend(queued);
    let steering = pending.clone();
    let (events, updates) = mpsc::channel(32);
    let initial = chat::Metrics::default();
    let (progress, metrics) = watch::channel(initial);
    let registry = sync::Arc::clone(registry);
    let task = execute(session, registry, events, progress, steering);
    let runtime = runtime::Handle::current();
    let task = tasks.spawn_on(task, &runtime);
    let running = pool::Running {
        progress: metrics,
        task,
        updates,
    };
    pool::State::Running(running)
}
