use super::{
    Contract, Request,
    sources::{self, Fact},
    status,
};
use crate::{
    Module,
    boundary::{self, count, text, variant},
    host,
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub status: status::Status,
    pub height: u16,
    pub facts: std::collections::BTreeMap<String, Fact>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Span {
    pub target: Option<String>,
    pub text: String,
}
pub type Rows = Vec<Vec<Span>>;
const SOURCE: &str = include_str!("../../../../extensions/src/pank/panel.gleam");
const ENTRY: &str = "import panel
import pank/panel as p
pub fn render(data:p.Snapshot)->List(List(p.Span)){panel.render(data)}";
pub const VIEW: Contract<Snapshot, Option<Rows>> = Contract {
    modules: |source| {
        vec![
            host::module("pank/facts", host::FACTS),
            host::module("pank/status", status::SOURCE),
            host::module("pank/sources", sources::SOURCE),
            host::module("pank/panel", SOURCE),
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
fn fact((name, value): (&String, &Fact)) -> Value {
    let data = match value {
        Fact::Missing => variant(0, []),
        Fact::Invalid => variant(1, []),
        Fact::Ready { completed, total } => variant(2, [count(*completed), count(*total)]),
        Fact::Text { value } => variant(3, [text(value)]),
    };
    variant(0, [text(name), data])
}
const SNAPSHOT: [schema::Field<Snapshot>; 3] = [
    ("status: pank/status.Status", |s| {
        schema::encode(&s.status, status::STATUS)
    }),
    ("height: Int", |s| count(s.height)),
    ("facts: List(Fact)", |s| {
        let facts = s.facts.iter().map(fact);
        run::list(facts, None)
    }),
];
pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::record(module, "Snapshot", SNAPSHOT)?;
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
pub(super) fn render(
    program: &run::Program,
    modules: &[Module],
    data: &Snapshot,
) -> Result<Rows, String> {
    let input = schema::encode(data, SNAPSHOT);
    let Value::List(items) = boundary::enter(program, modules, "render", input)? else {
        return {
            let reason = "Expected panel rows".into();
            Err(reason)
        };
    };
    run::items(&items).map(row).collect()
}
