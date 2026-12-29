use pank_gleam::contracts::chat;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Duration(#[from] std::num::TryFromIntError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Error,
    LaunchFailed(String),
    Rejected(String),
    Success,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Operation {
    Running(Instant),
    Settled {
        elapsed: Duration,
        finished: Option<Instant>,
        outcome: Outcome,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Change {
    pub call: String,
    pub index: usize,
    pub operation: Operation,
}

#[must_use]
#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Cancelled,
    Error,
    Success,
}

pub type Operations = BTreeMap<usize, Operation>;
pub type Calls = BTreeMap<String, Operations>;

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    call_id: String,
    duration_ms: u64,
    index: usize,
    status: Outcome,
    #[serde(rename = "type")]
    tag: Tag,
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Tag {
    Operation,
}

#[must_use]
pub fn start() -> Operation {
    let now = Instant::now();
    Operation::Running(now)
}

#[must_use]
pub fn settle(operation: Operation, outcome: Outcome) -> Operation {
    match operation {
        Operation::Running(started) => {
            let now = Instant::now();
            Operation::Settled {
                elapsed: now - started,
                finished: Some(now),
                outcome,
            }
        }
        Operation::Settled { .. } => operation,
    }
}

#[must_use]
pub fn state(operation: &Operation) -> &'static str {
    match operation {
        Operation::Running(_) => "running",
        Operation::Settled {
            outcome: Outcome::Error | Outcome::Rejected(_) | Outcome::LaunchFailed(_),
            ..
        } => "error",
        Operation::Settled {
            outcome: Outcome::Success,
            ..
        } => "success",
    }
}

#[must_use]
pub fn elapsed(operation: &Operation) -> Duration {
    match operation {
        Operation::Running(started) => started.elapsed(),
        Operation::Settled { elapsed, .. } => *elapsed,
    }
}

#[must_use]
pub fn finished(operation: &Operation) -> Option<Instant> {
    match operation {
        Operation::Running(_) => None,
        Operation::Settled { finished, .. } => *finished,
    }
}

fn settled_outcome(outcome: &Outcome) -> chat::SettledOutcome {
    match outcome {
        Outcome::Success => chat::SettledOutcome::Success,
        Outcome::Error => chat::SettledOutcome::Error,
        Outcome::Rejected(reason) => {
            let text = reason.clone();
            chat::SettledOutcome::Rejected(text)
        }
        Outcome::LaunchFailed(reason) => {
            let text = reason.clone();
            chat::SettledOutcome::LaunchFailed(text)
        }
    }
}

#[must_use]
pub fn elapsed_ms(duration: Duration) -> u64 {
    let seconds = duration.as_secs().saturating_mul(1000);
    let millis = duration.subsec_millis();
    let fraction = u64::from(millis);
    seconds.saturating_add(fraction)
}

#[must_use]
pub fn live(operation: &Operation) -> chat::LiveOperation {
    match operation {
        Operation::Running(started) => {
            let elapsed = started.elapsed();
            let ms = elapsed_ms(elapsed);
            chat::LiveOperation::Running(ms)
        }
        Operation::Settled {
            elapsed, outcome, ..
        } => chat::LiveOperation::Settled {
            elapsed_ms: elapsed_ms(*elapsed),
            outcome: settled_outcome(outcome),
        },
    }
}

#[must_use]
pub fn restored(operation: &Operation) -> Option<chat::RestoredOperation> {
    match operation {
        Operation::Running(_) => None,
        Operation::Settled {
            elapsed, outcome, ..
        } => Some(chat::RestoredOperation {
            elapsed_ms: elapsed_ms(*elapsed),
            outcome: settled_outcome(outcome),
        }),
    }
}

pub fn encode(change: &Change) -> Result<Option<Value>, Error> {
    let Operation::Settled {
        elapsed, outcome, ..
    } = &change.operation
    else {
        return Ok(None);
    };
    let milliseconds = elapsed.as_millis();
    let record = Record {
        call_id: change.call.clone(),
        duration_ms: u64::try_from(milliseconds)?,
        index: change.index,
        status: outcome.clone(),
        tag: Tag::Operation,
    };
    let value = serde_json::to_value(record)?;
    let entry = Some(value);
    Ok(entry)
}

pub fn decode(value: Value) -> Result<Change, Error> {
    let record: Record = serde_json::from_value(value)?;
    Ok(Change {
        call: record.call_id,
        index: record.index,
        operation: Operation::Settled {
            elapsed: Duration::from_millis(record.duration_ms),
            finished: None,
            outcome: record.status,
        },
    })
}
