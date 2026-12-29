use super::Contract;
use crate::{
    Module,
    boundary::{self, count, variant},
    host,
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Origin {
    User,
    Compact,
    Summary,
    Continuation,
    WorkerNotice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Done,
    Cancelled,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stop {
    pub origin: Origin,
    pub active_subagents: u32,
    pub outcome: Outcome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Decision {
    Skip,
    Notify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    Reminder(Option<u32>),
    Notify(Stop),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reply {
    Reminder(Option<String>),
    Notify(Decision),
}

const SOURCE: &str = include_str!("../../../../extensions/src/pank/stop.gleam");
const ENTRY: &str = "import pank/stop as s
import stop

pub fn reminder(tokens: s.Tokens) -> s.Reminder {
  stop.reminder(tokens)
}

pub fn notify(event: s.Stop) -> s.Decision {
  stop.notify(event)
}";

const STOP: [schema::Field<Stop>; 3] = [
    ("origin: Origin", |stop| encode_origin(stop.origin)),
    ("active_subagents: Int", |stop| count(stop.active_subagents)),
    ("outcome: Outcome", |stop| encode_outcome(stop.outcome)),
];

pub const STOP_POLICY: Contract<Request, Reply> = Contract {
    modules: |source| {
        vec![
            host::module("pank/stop", SOURCE),
            host::module("stop", source),
            host::module("pank_entry", ENTRY),
        ]
    },
    request: super::Request::Stop,
    reply: std::marker::PhantomData,
};

pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::variants(module, "Tokens", &[("Unknown", &[]), ("Count", &["Int"])])?;
    schema::variants(
        module,
        "Reminder",
        &[("NoReminder", &[]), ("Remind", &["String"])],
    )?;
    schema::variants(
        module,
        "Origin",
        &[
            ("User", &[]),
            ("Compact", &[]),
            ("Summary", &[]),
            ("Continuation", &[]),
            ("WorkerNotice", &[]),
        ],
    )?;
    schema::variants(
        module,
        "Outcome",
        &[("Done", &[]), ("Cancelled", &[]), ("Failed", &[])],
    )?;
    schema::record(module, "Stop", STOP)?;
    schema::variants(module, "Decision", &[("Skip", &[]), ("Notify", &[])])
}

fn encode_origin(origin: Origin) -> Value {
    let index = match origin {
        Origin::User => 0,
        Origin::Compact => 1,
        Origin::Summary => 2,
        Origin::Continuation => 3,
        Origin::WorkerNotice => 4,
    };
    variant(index, [])
}

fn encode_outcome(outcome: Outcome) -> Value {
    let index = match outcome {
        Outcome::Done => 0,
        Outcome::Cancelled => 1,
        Outcome::Failed => 2,
    };
    variant(index, [])
}

fn record(item: &Value) -> Result<(usize, &[Value]), String> {
    let Value::Record(record) = item else {
        let reason = "Expected a stop record".into();
        return Err(reason);
    };
    Ok((record.shape.index, &record.fields))
}

pub(super) fn answer(
    program: &run::Program,
    modules: &[Module],
    request: Request,
) -> Result<Reply, String> {
    match request {
        Request::Reminder(tokens) => {
            let input = match tokens {
                None => variant(0, []),
                Some(total) => variant(1, [count(total)]),
            };
            let reply = boundary::enter(program, modules, "reminder", input)?;
            match record(&reply)? {
                (0, []) => {
                    let output = Reply::Reminder(None);
                    Ok(output)
                }
                (1, [Value::Text(message)]) => {
                    let note = message.to_string();
                    let reminder = Some(note);
                    let output = Reply::Reminder(reminder);
                    Ok(output)
                }
                _ => {
                    let reason = "Invalid stop Reminder".into();
                    Err(reason)
                }
            }
        }
        Request::Notify(stop) => {
            let input = schema::encode(&stop, STOP);
            let reply = boundary::enter(program, modules, "notify", input)?;
            match record(&reply)? {
                (0, []) => {
                    let output = Reply::Notify(Decision::Skip);
                    Ok(output)
                }
                (1, []) => {
                    let output = Reply::Notify(Decision::Notify);
                    Ok(output)
                }
                _ => {
                    let reason = "Invalid stop Decision".into();
                    Err(reason)
                }
            }
        }
    }
}
