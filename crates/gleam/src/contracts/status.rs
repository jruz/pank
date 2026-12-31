pub use super::ui_schema::{
    Cache, Hook, Measurement, Status, Usage, Window, counts, measure, zero,
};
use super::{Contract, Request, sources, ui_schema};
use crate::{
    Module, boundary,
    domain::Rows,
    host,
    run::{self, Value},
    schema,
};

const ENTRY: &str = "import pank/scenario
import pank/sample_status
import statusline
import pank/status
pub fn render(data:status.Status) -> status.Rows {statusline.render(data)}
pub fn scenarios(_: Nil) -> List(scenario.Scenario(status.Status)) { sample_status.statusline() }";

pub const VIEW: Contract<Status, Rows> = Contract {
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
            host::module("statusline", source),
            host::module("pank_entry", ENTRY),
        ]
    },
    reply: std::marker::PhantomData,
    request: |data| {
        let data = Box::new(data);
        Request::Status(data)
    },
};

pub(super) fn render(
    program: &run::Program,
    modules: &[Module],
    data: &Status,
) -> Result<Rows, String> {
    let input = schema::encode(data, ui_schema::STATUS);
    snapshot(program, modules, input)
}

pub(super) fn snapshot(
    program: &run::Program,
    modules: &[Module],
    input: Value,
) -> Result<Rows, String> {
    let result = boundary::enter(program, modules, "render", input)?;
    boundary::rows(result)
}
