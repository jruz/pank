use std::{sync::Arc, time::Duration};
use tokio::{sync::watch, time::Instant};

#[derive(Clone, Copy)]
enum Outcome {
    Failure,
    Success,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
enum State {
    Failure {
        #[serde(skip)]
        until: Instant,
    },
    Pending,
    Success {
        #[serde(skip)]
        until: Instant,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Status {
    name: &'static str,
    #[serde(flatten)]
    state: State,
}

pub type Activity = watch::Sender<Option<Arc<Status>>>;
type Batch<E> = Result<Vec<Result<bool, E>>, E>;

const fn expiry(status: Status) -> Option<Instant> {
    match status.state {
        State::Pending => None,
        State::Failure { until } | State::Success { until } => Some(until),
    }
}

fn visible(status: &Status) -> Option<Status> {
    if expiry(*status).is_some_and(|until| until <= Instant::now()) {
        return None;
    }
    Some(*status)
}

#[must_use]
pub fn snapshot(activity: &Activity) -> Option<Status> {
    let current = activity.borrow();
    current.as_deref().and_then(visible)
}

pub async fn changed(activity: &Activity, shown: Option<Status>) {
    let mut updates = activity.subscribe();
    let changed = updates.wait_for(|current| current.as_deref().and_then(visible) != shown);
    if let Some(deadline) = shown.and_then(expiry) {
        tokio::select! {
            _ = changed => {},
            () = tokio::time::sleep_until(deadline) => {},
        }
    } else {
        drop(changed.await);
    }
}

fn settle(activity: &Activity, pending: &Arc<Status>, state: Option<Outcome>) {
    activity.send_if_modified(|current| {
        if !current
            .as_ref()
            .is_some_and(|entry| Arc::ptr_eq(entry, pending))
        {
            return false;
        }
        *current = state.map(|state| {
            let deadline = Instant::now() + Duration::from_secs(3);
            Arc::new(Status {
                state: match state {
                    Outcome::Failure => State::Failure { until: deadline },
                    Outcome::Success => State::Success { until: deadline },
                },
                ..**pending
            })
        });
        true
    });
}

pub async fn track<E, F>(activity: &Activity, event: &'static str, task: F) -> Batch<E>
where
    F: Future<Output = Batch<E>>,
{
    let name = event.trim_start_matches("on_");
    let pending = Arc::new(Status {
        name,
        state: State::Pending,
    });
    let started = Arc::clone(&pending);
    let current = Some(started);
    activity.send_replace(current);
    let guard = scopeguard::guard(pending, |entry| settle(activity, &entry, None));
    let result = task.await;
    let entry = scopeguard::ScopeGuard::into_inner(guard);
    let failure = Some(Outcome::Failure);
    let verdicts = result.inspect_err(|_| settle(activity, &entry, failure))?;
    let state = if verdicts.iter().any(Result::is_err) {
        failure
    } else {
        let ran = verdicts.iter().any(|verdict| matches!(verdict, Ok(true)));
        ran.then_some(Outcome::Success)
    };
    settle(activity, &entry, state);
    Ok(verdicts)
}

#[must_use]
pub fn fact(status: Status) -> pank_gleam::contracts::status::Hook {
    use pank_gleam::contracts::status::Hook;
    let name = status.name.to_owned();
    match status.state {
        State::Pending => Hook::Pending(name),
        State::Success { .. } => Hook::Success(name),
        State::Failure { .. } => Hook::Failure(name),
    }
}
