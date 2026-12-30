use super::model::{Destination, Error, Lifecycle, TurnResult};
use crate::{chat, events::WorkerState, outcome};

pub enum Delivery {
    Detached,
    Reported,
}

pub enum Next {
    Resume,
    Settle(Destination),
}

pub struct Transition {
    event: WorkerState,
    next: Next,
}

pub fn transition(lifecycle: &Lifecycle, queued: usize, turn: &TurnResult) -> Transition {
    let event = match (&turn.result, &turn.save, &turn.cleanup) {
        (Err(Error::Execution(chat::Error::Cancelled | chat::Error::Interrupted)), _, _) => {
            WorkerState::Cancelled
        }
        (Ok(_), Ok(()), Ok(())) => WorkerState::Completed,
        _ => WorkerState::Failed,
    };
    let next = match (&turn.save, &turn.cleanup, &turn.result) {
        (Err(_), _, _) => Next::Settle(Destination::SaveFailed),
        (_, Err(_), _) => Next::Settle(Destination::Failed),
        _ if matches!(lifecycle, Lifecycle::Active) && queued > 0 => Next::Resume,
        (_, _, Err(_)) => Next::Settle(Destination::Failed),
        _ => Next::Settle(Destination::Ready),
    };
    Transition { event, next }
}

pub fn into_parts(transition: Transition) -> (WorkerState, Next) {
    (transition.event, transition.next)
}

pub fn finish(turn: TurnResult, delivery: Delivery) -> Result<(), Error> {
    match (&turn.cleanup, delivery, &turn.save) {
        (Ok(()), Delivery::Reported, _) | (Ok(()), Delivery::Detached, Ok(())) => Ok(()),
        _ => {
            let execution = match turn.result {
                Ok(_) | Err(Error::NotStarted) => Ok(()),
                Err(error) => Err(error),
            };
            let saved = outcome::finish(execution, turn.save, Error::Multiple);
            outcome::finish(saved, turn.cleanup, Error::Multiple)
        }
    }
}
