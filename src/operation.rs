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

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Error,
    Success,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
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

#[derive(serde::Serialize)]
struct View {
    elapsed: f32,
    state: &'static str,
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
pub fn state(operation: Operation) -> &'static str {
    match operation {
        Operation::Running(_) => "running",
        Operation::Settled {
            outcome: Outcome::Error,
            ..
        } => "error",
        Operation::Settled {
            outcome: Outcome::Success,
            ..
        } => "success",
    }
}

#[must_use]
pub fn elapsed(operation: Operation) -> Duration {
    match operation {
        Operation::Running(started) => started.elapsed(),
        Operation::Settled { elapsed, .. } => elapsed,
    }
}

#[must_use]
pub fn finished(operation: Operation) -> Option<Instant> {
    match operation {
        Operation::Running(_) => None,
        Operation::Settled { finished, .. } => finished,
    }
}

pub fn view(operations: &Operations) -> serde_json::Result<Value> {
    let rows = operations
        .iter()
        .map(|(index, operation)| {
            let row = View {
                elapsed: elapsed(*operation).as_secs_f32(),
                state: state(*operation),
            };
            (index, row)
        })
        .collect::<BTreeMap<_, _>>();
    serde_json::to_value(rows)
}

pub fn encode(change: &Change) -> Result<Option<Value>, Error> {
    let Operation::Settled {
        elapsed, outcome, ..
    } = change.operation
    else {
        return Ok(None);
    };
    let milliseconds = elapsed.as_millis();
    let record = Record {
        call_id: change.call.clone(),
        duration_ms: u64::try_from(milliseconds)?,
        index: change.index,
        status: outcome,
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
