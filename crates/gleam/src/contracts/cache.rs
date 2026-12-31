use super::{Contract, Request, sources, ui_schema};
use crate::{
    Module,
    boundary::{self, optional},
    host,
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};

pub use super::ui_schema::Timing;

#[derive(Clone, Default, Serialize, Deserialize)]
pub enum Notice {
    #[default]
    Hidden,
    Expired(ui_schema::MessageRow),
}

const ENTRY: &str = "import pank/scenario
import pank/sample_status
import cache
import pank/status as s
pub fn render(data: s.Optional(s.Timing)) -> s.CacheNotice { cache.render(data) }
pub fn scenarios(_: Nil) -> List(scenario.Scenario(s.Optional(s.Timing))) { sample_status.cache() }";

pub const VIEW: Contract<Option<Timing>, Notice> = Contract {
    modules: |source| {
        vec![
            host::module("pank/facts", host::FACTS),
            host::module("pank/sources", sources::SOURCE),
            host::module("pank/status", ui_schema::STATUS_SOURCE),
            host::module(
                "pank/scenario",
                include_str!("../../../../extensions/src/pank/scenario.gleam"),
            ),
            host::module(
                "pank/sample_status",
                include_str!("../../../../extensions/src/pank/sample_status.gleam"),
            ),
            host::module("cache", source),
            host::module("pank_entry", ENTRY),
        ]
    },
    request: Request::Cache,
    reply: std::marker::PhantomData,
};

pub(super) fn render(
    program: &run::Program,
    modules: &[Module],
    timing: Option<Timing>,
) -> Result<Notice, String> {
    let input = optional(timing, |t| schema::encode(&t, ui_schema::TIMING));
    snapshot(program, modules, input)
}

pub(super) fn snapshot(
    program: &run::Program,
    modules: &[Module],
    input: Value,
) -> Result<Notice, String> {
    let Value::Record(record) = boundary::enter(program, modules, "render", input)? else {
        let message = "Expected cache notice".to_owned();
        return Err(message);
    };
    match (record.shape.index, record.fields.as_ref()) {
        (0, []) => Ok(Notice::Hidden),
        (1, [Value::Text(target), Value::Text(message)]) => {
            let row = ui_schema::MessageRow {
                target: target.to_string(),
                text: message.to_string(),
            };
            let notice = Notice::Expired(row);
            Ok(notice)
        }
        _ => {
            let message = "Invalid cache notice".to_owned();
            Err(message)
        }
    }
}
