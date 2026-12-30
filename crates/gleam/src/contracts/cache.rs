use super::{Contract, Request, chat, sources, status};
use crate::{
    Module,
    boundary::{self, count, optional, text},
    host,
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Timing {
    pub window: chat::CacheWindow,
    pub received: Option<u64>,
    pub input_tokens: Option<u32>,
    pub reference_min_tokens: u32,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub enum Notice {
    #[default]
    Hidden,
    Countdown(chat::MessageRow),
    Expired(chat::MessageRow),
}

const ENTRY: &str = "import cache
import pank/status as s
pub fn render(data: s.Optional(s.Timing)) -> s.CacheNotice { cache.render(data) }";

pub const VIEW: Contract<Option<Timing>, Notice> = Contract {
    modules: |source| {
        vec![
            host::module("pank/facts", host::FACTS),
            host::module("pank/sources", sources::SOURCE),
            host::module("pank/status", status::SOURCE),
            host::module("cache", source),
            host::module("pank_entry", ENTRY),
        ]
    },
    request: Request::Cache,
    reply: std::marker::PhantomData,
};

fn seconds(value: u64) -> Value {
    let maximum = i64::MAX.cast_unsigned();
    let bounded = value.min(maximum).cast_signed();
    Value::Integer(bounded)
}

pub(super) const TIMING: [schema::Field<Timing>; 8] = [
    ("provider: String", |t| text(&t.window.provider)),
    ("cached: Bool", |t| Value::Boolean(t.window.cached)),
    ("sent: Int", |t| seconds(t.window.sent)),
    ("lifetime: Int", |t| seconds(t.window.lifetime)),
    ("now: Int", |t| seconds(t.window.now)),
    ("received: Optional(Int)", |t| optional(t.received, seconds)),
    ("input_tokens: Optional(Int)", |t| {
        optional(t.input_tokens, count)
    }),
    ("reference_min_tokens: Int", |t| {
        count(t.reference_min_tokens)
    }),
];

pub(super) fn render(
    program: &run::Program,
    modules: &[Module],
    timing: Option<Timing>,
) -> Result<Notice, String> {
    let input = optional(timing, |t| schema::encode(&t, TIMING));
    let Value::Record(record) = boundary::enter(program, modules, "render", input)? else {
        let message = "Expected cache notice".to_owned();
        return Err(message);
    };
    match (record.shape.index, record.fields.as_ref()) {
        (0, []) => Ok(Notice::Hidden),
        (index @ (1 | 2), [Value::Text(target), Value::Text(message)]) => {
            let row = chat::MessageRow {
                target: target.to_string(),
                text: message.to_string(),
            };
            let notice = if index == 1 {
                Notice::Countdown(row)
            } else {
                Notice::Expired(row)
            };
            Ok(notice)
        }
        _ => {
            let message = "Invalid cache notice".to_owned();
            Err(message)
        }
    }
}
