use super::{
    Contract, Request,
    sources::{self, Fact},
    ui_schema::{self, fact},
};
use crate::{
    Module,
    boundary::{self, count},
    host,
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub status: ui_schema::Status,
    pub height: u16,
    pub facts: BTreeMap<String, Fact>,
    pub published: BTreeMap<String, Fact>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Span {
    pub target: Option<String>,
    pub text: String,
}
pub type Rows = Vec<Vec<Span>>;
const SOURCE: &str = include_str!("../../../../extensions/src/pank/panel.gleam");
const ENTRY: &str = "import pank/scenario
import pank/sample_panel
import panel
import pank/panel as p
pub fn subscriptions(_: Nil) -> List(String) { panel.subscriptions() }
pub fn render(data:p.Snapshot)->List(List(p.Span)){panel.render(data)}
pub fn scenarios(_: Nil) -> List(scenario.Scenario(p.Snapshot)) { sample_panel.panel() }";
pub const VIEW: Contract<Snapshot, Option<Rows>> = Contract {
    modules: |source| {
        vec![
            host::module("pank/facts", host::FACTS),
            host::module("pank/sources", sources::SOURCE),
            host::module("pank/status", ui_schema::STATUS_SOURCE),
            host::module("pank/panel", SOURCE),
            host::module(
                "pank/scenario",
                include_str!("../../../../extensions/src/pank/scenario.gleam"),
            ),
            host::module(
                "pank/sample_status",
                include_str!("../../../../extensions/src/pank/sample_status.gleam"),
            ),
            host::module(
                "pank/sample_panel",
                include_str!("../../../../extensions/src/pank/sample_panel.gleam"),
            ),
            host::module("panel", source),
            host::module("pank_entry", ENTRY),
        ]
    },
    request: |data| {
        let data = Box::new(data);
        Request::Panel(data)
    },
    reply: std::marker::PhantomData,
};

struct Panel<'a> {
    snapshot: &'a Snapshot,
    published: BTreeMap<&'a String, &'a Fact>,
}
fn fields<'a>() -> [schema::Field<Panel<'a>>; 4] {
    [
        ("status: pank/status.Status", |s| {
            schema::encode(&s.snapshot.status, ui_schema::STATUS)
        }),
        ("height: Int", |s| count(s.snapshot.height)),
        ("facts: List(Fact)", |s| {
            let facts = s.snapshot.facts.iter().map(fact);
            run::list(facts, None)
        }),
        ("published: List(Fact)", |s| {
            let facts = s
                .published
                .iter()
                .map(|(&name, &value)| fact((name, value)));
            run::list(facts, None)
        }),
    ]
}
pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    let snapshot = fields();
    schema::record(module, "Snapshot", snapshot)?;
    schema::variants(
        module,
        "Fact",
        &[("Fact", &["name: String", "value: pank/sources.Fact"])],
    )?;
    schema::variants(
        module,
        "Span",
        &[
            ("Plain", &["String"]),
            ("Styled", &["target: String", "text: String"]),
        ],
    )
}
fn span(value: &Value) -> Result<Span, String> {
    let Value::Record(r) = value else {
        return {
            let reason = "Expected a panel span".into();
            Err(reason)
        };
    };
    match r.fields.as_ref() {
        [Value::Text(body)] => Ok(Span {
            target: None,
            text: body.to_string(),
        }),
        [Value::Text(name), Value::Text(body)] => {
            let name = name.to_string();
            Ok(Span {
                target: Some(name),
                text: body.to_string(),
            })
        }
        _ => {
            let reason = "Invalid panel span".into();
            Err(reason)
        }
    }
}
fn row(value: &Value) -> Result<Vec<Span>, String> {
    let Value::List(items) = value else {
        return {
            let reason = "Expected a panel row".into();
            Err(reason)
        };
    };
    run::items(items).map(span).collect()
}
fn select<'a>(snapshot: &'a Snapshot, subscriptions: &Value) -> Result<Panel<'a>, String> {
    let Value::List(names) = subscriptions else {
        let reason = "Expected a list of panel subscriptions".to_owned();
        return Err(reason);
    };
    let mut published = BTreeMap::new();
    for item in run::items(names) {
        let Value::Text(name) = item else {
            let reason = "Expected a panel fact name".to_owned();
            return Err(reason);
        };
        let name: &str = name;
        if let Some((key, value)) = snapshot.published.get_key_value(name) {
            published.insert(key, value);
        }
    }
    Ok(Panel {
        snapshot,
        published,
    })
}
pub(super) fn render(
    program: &run::Program,
    modules: &[Module],
    data: &Snapshot,
) -> Result<Rows, String> {
    let subscriptions = boundary::enter(program, modules, "subscriptions", Value::Nil)?;
    let panel = select(data, &subscriptions)?;
    let fields = fields();
    let input = schema::encode(&panel, fields);
    snapshot(program, modules, input)
}

pub(super) fn snapshot(
    program: &run::Program,
    modules: &[Module],
    input: Value,
) -> Result<Rows, String> {
    let Value::List(items) = boundary::enter(program, modules, "render", input)? else {
        return {
            let reason = "Expected panel rows".into();
            Err(reason)
        };
    };
    run::items(&items).map(row).collect()
}
