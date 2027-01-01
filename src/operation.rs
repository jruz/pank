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

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Invocation {
    pub arguments: String,
    pub name: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Operation {
    Running(Instant, Option<Box<Invocation>>),
    Settled {
        elapsed: Duration,
        finished: Option<Instant>,
        invocation: Option<Box<Invocation>>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    invocation: Option<Box<Invocation>>,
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
    Operation::Running(now, None)
}

#[must_use]
pub fn settle(operation: Operation, outcome: Outcome) -> Operation {
    match operation {
        Operation::Running(started, invocation) => {
            let now = Instant::now();
            Operation::Settled {
                elapsed: now - started,
                finished: Some(now),
                invocation,
                outcome,
            }
        }
        Operation::Settled { .. } => operation,
    }
}

#[must_use]
pub fn invocation(operation: &Operation) -> Option<&Invocation> {
    match operation {
        Operation::Running(_, call)
        | Operation::Settled {
            invocation: call, ..
        } => call.as_deref(),
    }
}

#[must_use]
pub fn state(operation: &Operation) -> &'static str {
    match operation {
        Operation::Running(..) => "running",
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
        Operation::Running(started, _) => started.elapsed(),
        Operation::Settled { elapsed, .. } => *elapsed,
    }
}

#[must_use]
pub fn finished(operation: &Operation) -> Option<Instant> {
    match operation {
        Operation::Running(..) => None,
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
        Operation::Running(started, _) => {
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
        Operation::Running(..) => None,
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
        elapsed,
        outcome,
        invocation,
        ..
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
        invocation: invocation.clone(),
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
            invocation: record.invocation,
            outcome: record.status,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::{Change, Invocation, Operation, Outcome};

    #[test]
    fn nested_failure_retains_dispatch_index_and_arguments_on_replay() {
        let read = Box::new(Invocation {
            arguments: r#"{"path":"missing"}"#.to_owned(),
            name: "read".to_owned(),
        });
        let now = std::time::Instant::now();
        let invocation = Some(read);
        let started = Operation::Running(now, invocation);
        let change = Change {
            call: "script".to_owned(),
            index: 3,
            operation: super::settle(started, Outcome::Error),
        };
        let record = super::encode(&change).expect("encode").expect("settled");
        let restored = super::decode(record).expect("restore");
        assert_eq!(restored.index, change.index);
        assert_eq!(
            super::invocation(&restored.operation),
            super::invocation(&change.operation)
        );
        assert_eq!(super::state(&restored.operation), "error");
    }
}
