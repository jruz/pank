use super::{Contract, Request};
use crate::{
    Module,
    boundary::{self, text, variant},
    host,
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
pub type Facts = BTreeMap<String, Fact>;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum State {
    Ready(String),
    Missing,
    Invalid,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct File {
    pub name: String,
    pub path: String,
    pub state: State,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum Fact {
    Missing,
    Invalid,
    Ready { completed: i64, total: i64 },
    Text { value: String },
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Publication {
    pub sources: BTreeMap<String, String>,
    pub values: BTreeMap<String, Fact>,
}
pub(super) const SOURCE: &str = include_str!("../../../../extensions/src/pank/sources.gleam");
const ENTRY: &str = "import facts
import pank/sources as s
fn values(files:List(s.File))->List(s.Fact){case files {[] -> []
 [file,..rest] -> [facts.publish(file),..values(rest)]}}
pub fn render(files: List(s.File))->s.Publication{s.Publication(facts.sources(),values(files))}";
pub const VIEW: Contract<Vec<File>, Option<Publication>> = Contract {
    modules: |source| {
        vec![
            host::module("pank/sources", SOURCE),
            host::module("facts", source),
            host::module("pank_entry", ENTRY),
        ]
    },
    request: Request::Sources,
    reply: std::marker::PhantomData,
};
pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::variants(
        module,
        "State",
        &[
            ("Ready", &["text: String", "lines: List(String)"]),
            ("Missing", &[]),
            ("Invalid", &[]),
        ],
    )?;
    schema::variants(
        module,
        "Source",
        &[("Source", &["name: String", "path: String"])],
    )?;
    schema::variants(
        module,
        "File",
        &[("File", &["source: Source", "state: State"])],
    )?;
    schema::variants(
        module,
        "Fact",
        &[
            ("Unavailable", &[]),
            ("Malformed", &[]),
            ("Progress", &["completed: Int", "total: Int"]),
            ("Text", &["String"]),
        ],
    )?;
    schema::variants(
        module,
        "Publication",
        &[(
            "Publication",
            &["sources: List(Source)", "values: List(Fact)"],
        )],
    )
}
fn file(f: &File) -> Value {
    let source = variant(0, [text(&f.name), text(&f.path)]);
    let state = match &f.state {
        State::Missing => variant(1, []),
        State::Invalid => variant(2, []),
        State::Ready(body) => {
            let lines = body
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(text);
            let lines = run::list(lines, None);
            variant(0, [text(body), lines])
        }
    };
    variant(0, [source, state])
}
fn sources(items: &run::List) -> Result<BTreeMap<String, String>, String> {
    let mut sources = BTreeMap::new();
    for item in run::items(items) {
        let Value::Record(r) = item else {
            return {
                let reason = "Expected source".into();
                Err(reason)
            };
        };
        let [Value::Text(name), Value::Text(path)] = r.fields.as_ref() else {
            return {
                let reason = "Invalid source".into();
                Err(reason)
            };
        };
        let key = name.to_string();
        let path = path.to_string();
        if name.trim().is_empty() || path.trim().is_empty() || sources.insert(key, path).is_some() {
            return Err(format!("Invalid or repeated source: {name}"));
        }
    }
    Ok(sources)
}
fn fact(item: &Value) -> Result<Fact, String> {
    let Value::Record(r) = item else {
        return {
            let reason = "Expected fact".into();
            Err(reason)
        };
    };
    match (r.shape.index, r.fields.as_ref()) {
        (0, []) => Ok(Fact::Missing),
        (1, []) => Ok(Fact::Invalid),
        (2, [Value::Integer(done), Value::Integer(total)]) if 0 <= *done && done <= total => {
            Ok(Fact::Ready {
                completed: *done,
                total: *total,
            })
        }
        (3, [Value::Text(value)]) => Ok(Fact::Text {
            value: value.to_string(),
        }),
        _ => {
            let reason = "Invalid fact".into();
            Err(reason)
        }
    }
}
pub(super) fn render(
    program: &run::Program,
    modules: &[Module],
    files: &[File],
) -> Result<Option<Publication>, String> {
    let inputs = files.iter().map(file);
    let input = run::list(inputs, None);
    let Value::Record(r) = boundary::enter(program, modules, "render", input)? else {
        return {
            let reason = "Expected publication".into();
            Err(reason)
        };
    };
    let [Value::List(names), Value::List(items)] = r.fields.as_ref() else {
        return {
            let reason = "Invalid publication".into();
            Err(reason)
        };
    };
    let sources = sources(names)?;
    let mut values = BTreeMap::new();
    let replies = run::items(items);
    for (f, item) in files.iter().zip(replies) {
        if sources.get(&f.name) == Some(&f.path) {
            let value = fact(item)?;
            let name = f.name.clone();
            values.insert(name, value);
        }
    }
    let result = Some(Publication { sources, values });
    Ok(result)
}
