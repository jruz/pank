use super::{context, sources, ui_schema};
use crate::{
    boundary::{self, count, variant},
    primitives::{self, Module},
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};

pub use super::ui_schema::Timing;

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub enum SessionContext {
    Unavailable,
    Active(Timing, std::num::NonZeroU32),
    Budget(u32, std::num::NonZeroU32),
    ModelChanged {
        previous: String,
        selected: String,
        input: Option<u32>,
        reference_min_tokens: u32,
        limit: std::num::NonZeroU32,
    },
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub enum NextContext {
    #[default]
    Continue,
    Reference(ui_schema::MessageRow),
    Compact(ui_schema::MessageRow),
}

const ENTRY: &str = "import pank/scenario
import pank/sample_status
import context
import pank/status as s
pub fn render(data: s.SessionContext) -> s.NextContext { context.next(data) }
pub fn scenarios(_: Nil) -> List(scenario.Scenario(s.SessionContext)) { sample_status.cache() }";

pub fn modules(source: &str) -> Vec<Module> {
    vec![
        primitives::module("pank/facts", primitives::FACTS),
        primitives::module("pank/sources", sources::SOURCE),
        primitives::module("pank/status", ui_schema::STATUS_SOURCE),
        primitives::module(
            "pank/scenario",
            include_str!("../../../../extensions/src/pank/scenario.gleam"),
        ),
        primitives::module(
            "pank/sample_status",
            include_str!("../../../../extensions/src/pank/sample_status.gleam"),
        ),
        primitives::modal_module(),
        primitives::module("pank/context", context::TYPES),
        primitives::module("context", source),
        primitives::module("pank_entry", ENTRY),
    ]
}

pub(super) fn render(
    program: &run::Program,
    modules: &[Module],
    session: SessionContext,
) -> Result<NextContext, String> {
    let input = match session {
        SessionContext::Unavailable => variant(0, []),
        SessionContext::Active(timing, window) => {
            let limit = window.get();
            variant(
                1,
                [schema::encode(&timing, ui_schema::TIMING), count(limit)],
            )
        }
        SessionContext::ModelChanged {
            previous,
            selected,
            input,
            reference_min_tokens,
            limit,
        } => {
            let window = limit.get();
            let fields = [
                boundary::text(&previous),
                boundary::text(&selected),
                boundary::optional(input, count),
                count(reference_min_tokens),
                count(window),
            ];
            variant(3, fields)
        }
        SessionContext::Budget(input, window) => {
            let limit = window.get();
            variant(2, [count(input), count(0), count(limit)])
        }
    };
    snapshot(program, modules, input)
}

pub(super) fn snapshot(
    program: &run::Program,
    modules: &[Module],
    input: Value,
) -> Result<NextContext, String> {
    let Value::Record(record) = boundary::enter(program, modules, "render", input)? else {
        let message = "Expected next context decision".to_owned();
        return Err(message);
    };
    match (record.shape.index, record.fields.as_ref()) {
        (0, []) => Ok(NextContext::Continue),
        (kind @ (1 | 2), [Value::Text(target), Value::Text(message)]) => {
            let row = ui_schema::MessageRow {
                target: target.to_string(),
                text: message.to_string(),
            };
            let notice = if kind == 1 {
                NextContext::Reference(row)
            } else {
                NextContext::Compact(row)
            };
            Ok(notice)
        }
        _ => {
            let message = "Invalid next context decision".to_owned();
            Err(message)
        }
    }
}
