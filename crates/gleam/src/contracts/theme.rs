use super::{Contract, Request};
use crate::{
    Module, boundary, host,
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[derive(Clone, Serialize, Deserialize)]
pub enum Attribute {
    Foreground(String),
    Background(String),
    Bold,
    Italic,
    Strike,
    Underline,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Theme {
    pub colors: BTreeMap<String, String>,
    pub targets: BTreeMap<String, Vec<Attribute>>,
}
const SOURCE: &str = include_str!("../../../../extensions/src/pank/theme.gleam");
const ENTRY: &str = "import pank/scenario
import theme
import pank/theme as t
pub fn render(_input:Bool) -> List(t.Declaration) {theme.render()}
pub fn scenarios(_: Nil) -> List(scenario.Scenario(Nil)) { scenario.single(\"palette\") }";
pub const VIEW: Contract<(), Option<Theme>> = Contract {
    modules: |source| {
        vec![
            host::module("pank/theme", SOURCE),
            host::module(
                "pank/scenario",
                include_str!("../../../../extensions/src/pank/scenario.gleam"),
            ),
            host::module("theme", source),
            host::module("pank_entry", ENTRY),
        ]
    },
    request: |()| Request::Theme,
    reply: std::marker::PhantomData,
};
pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::variants(
        module,
        "Attribute",
        &[
            ("Foreground", &["String"]),
            ("Background", &["String"]),
            ("Bold", &[]),
            ("Italic", &[]),
            ("Strike", &[]),
            ("Underline", &[]),
        ],
    )?;
    schema::variants(
        module,
        "Declaration",
        &[
            ("Color", &["name: String", "value: String"]),
            ("Target", &["name: String", "style: List(Attribute)"]),
        ],
    )
}
fn attribute(item: &Value) -> Result<Attribute, String> {
    let Value::Record(r) = item else {
        return {
            let reason = "Expected style attribute".into();
            Err(reason)
        };
    };
    match (r.shape.index, r.fields.as_ref()) {
        (0, [Value::Text(n)]) => {
            let name = n.to_string();
            let attr = Attribute::Foreground(name);
            Ok(attr)
        }
        (1, [Value::Text(n)]) => {
            let name = n.to_string();
            let attr = Attribute::Background(name);
            Ok(attr)
        }
        (2, []) => Ok(Attribute::Bold),
        (3, []) => Ok(Attribute::Italic),
        (4, []) => Ok(Attribute::Strike),
        (5, []) => Ok(Attribute::Underline),
        _ => {
            let reason = "Invalid style attribute".into();
            Err(reason)
        }
    }
}
pub(super) fn render(program: &run::Program, modules: &[Module]) -> Result<Option<Theme>, String> {
    let input = Value::Boolean(true);
    let Value::List(items) = boundary::enter(program, modules, "render", input)? else {
        return {
            let reason = "Expected theme declarations".into();
            Err(reason)
        };
    };
    let mut colors = BTreeMap::new();
    let mut targets = BTreeMap::new();
    for item in run::items(&items) {
        let Value::Record(r) = item else {
            return {
                let reason = "Expected theme declaration".into();
                Err(reason)
            };
        };
        match r.fields.as_ref() {
            [Value::Text(name), Value::Text(value)] => {
                let name = name.to_string();
                let code = value.to_string();
                colors.insert(name, code);
            }
            [Value::Text(name), Value::List(style)] if !name.is_empty() => {
                let attrs = run::items(style)
                    .map(attribute)
                    .collect::<Result<Vec<_>, _>>()?;
                let name = name.to_string();
                targets.insert(name, attrs);
            }
            _ => {
                return {
                    let reason = "Invalid theme declaration".into();
                    Err(reason)
                };
            }
        }
    }
    let result = Some(Theme { colors, targets });
    Ok(result)
}
