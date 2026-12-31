pub use super::ui_schema::{
    Billable, Cache, Hook, Measurement, Status, Usage, Window, counts, measure, zero,
};
use super::{sources, ui_schema};
use crate::{
    boundary,
    domain::Rows,
    primitives::{self, Module},
    run::{self, Value},
    schema,
};

const ENTRY: &str = "import pank/scenario
import pank/sample_status
import statusline
import pank/status
pub fn render(data:status.Status) -> status.Rows {statusline.render(data)}
pub fn scenarios(_: Nil) -> List(scenario.Scenario(status.Status)) { sample_status.statusline() }";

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
        primitives::module(
            "pank/budget",
            include_str!("../../../../extensions/src/pank/budget.gleam"),
        ),
        primitives::module("statusline", source),
        primitives::module("pank_entry", ENTRY),
    ]
}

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
