use nix::{errno::Errno, time::ClockId};
use std::{pin::Pin, sync::mpsc, time::Duration};
use steel::steel_vm::ThreadStateController;
use tokio::{sync::oneshot, task, time};

const GRACE: Duration = Duration::from_secs(1);
const LIMIT: Duration = Duration::from_secs(2);
const RETRY: Duration = Duration::from_millis(10);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("extension cancelled")]
    Cancelled,
    #[error("Cannot measure processor time: {0}")]
    Clock(#[from] Errno),
    #[error("extension result was lost")]
    Lost(#[from] mpsc::RecvError),
    #[error("Processor time measurement stopped")]
    Measurement(#[from] oneshot::error::RecvError),
    #[error(transparent)]
    Task(#[from] task::JoinError),
    #[error("extension timed out")]
    Timeout,
}

pub struct Supervision<T> {
    _guard: oneshot::Sender<()>,
    outcome: task::JoinHandle<Result<T, Error>>,
}

pub enum Attempt<Kept, Output> {
    Finished(Kept, Output),
    Running(Supervision<Kept>),
}

fn processor_time() -> Result<Duration, Errno> {
    let used = ClockId::CLOCK_THREAD_CPUTIME_ID.now()?;
    let duration = Duration::from(used);
    Ok(duration)
}

fn spend(outcome: &oneshot::Sender<Result<(), Errno>>) -> Result<(), Errno> {
    let share = processor_time()? + LIMIT;
    while !outcome.is_closed() && processor_time()? < share {
        std::hint::spin_loop();
    }
    Ok(())
}

async fn fair_share_spent() -> Result<(), Error> {
    time::sleep(GRACE).await;
    let (outcome, spent) = oneshot::channel();
    task::spawn_blocking(move || {
        let result = spend(&outcome);
        if let Err(_finished) = outcome.send(result) {
            tracing::trace!("Extension finished within its share");
        }
    });
    spent.await??;
    Ok(())
}

async fn halt<T>(control: ThreadStateController, worker: task::JoinHandle<T>)
where
    T: Send,
{
    while !worker.is_finished() {
        control.interrupt();
        time::sleep(RETRY).await;
    }
}

async fn supervise<T>(
    control: ThreadStateController,
    mut worker: task::JoinHandle<T>,
    cancelled: oneshot::Receiver<()>,
) -> Result<T, Error>
where
    T: Send + 'static,
{
    let reason = tokio::select! {
        biased;
        finished = &mut worker => return finished.map_err(Error::Task),
        _dropped = cancelled => Error::Cancelled,
        spent = fair_share_spent() => match spent {
            Ok(()) => Error::Timeout,
            Err(error) => error,
        },
    };
    let stopping = halt(control, worker);
    tokio::spawn(stopping);
    Err(reason)
}

pub async fn settled<T>(supervision: &mut Supervision<T>) -> Result<T, Error> {
    (&mut supervision.outcome).await?
}

pub fn attempt<Kept, Output, Work>(
    control: ThreadStateController,
    patience: Duration,
    work: Work,
) -> Attempt<Kept, Output>
where
    Kept: Send + 'static,
    Output: Send + 'static,
    Work: FnOnce() -> (Kept, Output) + Send + 'static,
{
    let (sender, results) = mpsc::channel();
    let worker = task::spawn_blocking(move || {
        let result = work();
        if let Err(_abandoned) = sender.send(result) {
            tracing::trace!("Extension result abandoned");
        }
    });
    match results.recv_timeout(patience) {
        Ok((kept, output)) => return Attempt::Finished(kept, output),
        Err(error) => tracing::debug!(%error, "Extension still running"),
    }
    let (guard, cancelled) = oneshot::channel();
    let supervision = supervise(control, worker, cancelled);
    let outcome = tokio::spawn(async move {
        supervision.await?;
        let (kept, _output) = results.recv()?;
        Ok(kept)
    });
    Attempt::Running(Supervision {
        _guard: guard,
        outcome,
    })
}

pub fn run<T, Work>(
    control: ThreadStateController,
    work: Work,
) -> Pin<Box<impl Future<Output = Result<T, Error>>>>
where
    T: Send + 'static,
    Work: FnOnce() -> T + Send + 'static,
{
    let (guard, cancelled) = oneshot::channel();
    let worker = task::spawn_blocking(work);
    let supervision = supervise(control, worker, cancelled);
    Box::pin(async move {
        let result = tokio::spawn(supervision).await?;
        drop(guard);
        result
    })
}
