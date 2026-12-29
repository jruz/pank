use super::model;
use crate::{
    chat, instructions, jobs, sessions,
    steering::{self, Steering},
};
use std::sync;
use tokio::{
    runtime,
    sync::{mpsc, watch},
    task,
};

async fn prepare(
    session: &mut model::Session,
    registry: &jobs::Registry,
) -> Result<(), model::Error> {
    sessions::flush(&mut session.history, false).await?;
    if matches!(session.preparation, model::Preparation::Assigned) {
        let cwd = jobs::workspace(registry).ok_or(model::Error::MissingWorkspace)?;
        let snapshot =
            instructions::load_in(&session.role.profile, &session.launch.instructions, cwd).await?;
        session.history.instructions = snapshot;
        session.preparation = model::Preparation::Prepared;
    }
    Ok(())
}

async fn execute(
    mut session: Box<model::Session>,
    registry: jobs::Registry,
    sender: mpsc::Sender<chat::Update>,
    progress: watch::Sender<chat::Metrics>,
    steering: Steering,
) -> model::Completion {
    if let Err(error) = prepare(&mut session, &registry).await {
        let (result, save) = if let model::Error::Save(failure) = error {
            (Err(model::Error::NotStarted), Err(failure))
        } else {
            (Err(error), Ok(()))
        };
        return model::Completion {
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
    let turn = chat::Turn {
        context: role.context,
        agent: chat::Agent::Delegated(&role.tools),
        handlers: Some(&launch.handlers),
        origin: crate::events::TurnOrigin::User,
        progress: Some(progress),
        registry: &registry,
        steering,
    };
    let policy = chat::Policy {
        response_timeout: launch.response_timeout,
        resume: launch.resume_after_limit,
        retries: launch.request_retries,
        strategy: launch.edit_strategy,
    };
    let request = chat::run_turn(
        &launch.client,
        launch.port,
        &role.provider,
        history,
        &sender,
        turn,
        policy,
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
    let pending = sessions::complete(history).await;
    sessions::finish_pending(history, "cancelled");
    let save = match pending {
        Ok(()) => sessions::flush(history, false).await,
        Err(error) => Err(error),
    };
    model::Completion {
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
) -> Result<chat::Reply, model::Error> {
    let metrics = tokio::select! {
        value = request => value,
        () = sender.closed() => Err(chat::Error::Interrupted),
    }?;
    Ok(metrics)
}

pub fn begin(
    tasks: &mut task::JoinSet<model::Completion>,
    mut session: Box<model::Session>,
    registry: &jobs::Registry,
    pending: &Steering,
) -> model::State {
    let queued = steering::take(pending)
        .into_iter()
        .map(|message| model::user(&message));
    session.history.history.extend(queued);
    let steering = pending.clone();
    let (events, updates) = mpsc::channel(32);
    let initial = chat::Metrics::default();
    let (progress, metrics) = watch::channel(initial);
    let registry = sync::Arc::clone(registry);
    let task = execute(session, registry, events, progress, steering);
    let runtime = runtime::Handle::current();
    let task = tasks.spawn_on(task, &runtime);
    let running = model::Running {
        progress: metrics,
        task,
        updates,
    };
    model::State::Running(running)
}

pub fn resume(
    tasks: &mut task::JoinSet<model::Completion>,
    mut worker: model::Worker,
) -> model::Worker {
    if let model::State::Settled(model::Finished {
        destination:
            model::Destination::Ready(session)
            | model::Destination::Failed(session)
            | model::Destination::SaveFailed(session),
        ..
    }) = worker.state
    {
        worker.output.clear();
        worker.delay = None;
        worker.state = begin(tasks, session, &worker.registry, &worker.pending);
    }
    worker
}
