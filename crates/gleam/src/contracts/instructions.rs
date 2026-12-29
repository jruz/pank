use super::Contract;
use crate::{
    Module,
    boundary::{self, text, variant},
    host,
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Order {
    pub global: Vec<String>,
    pub project: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub path: String,
    pub directory: String,
    pub text: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectedSkill {
    pub path: String,
    pub prompt: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    Order,
    Skills {
        items: Vec<Skill>,
        excluded: Vec<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reply {
    Order(Order),
    Skills(Vec<SelectedSkill>),
}

const SOURCE: &str = include_str!("../../../../extensions/src/pank/instructions.gleam");
const ENTRY: &str = "import instructions
import pank/instructions as i

pub fn order(_: Bool) -> i.Order {
  instructions.order()
}

pub fn skills(input: #(List(i.Skill), List(String))) -> List(i.SelectedSkill) {
  instructions.skills(input.0, input.1)
}";

const SKILL: [schema::Field<Skill>; 5] = [
    ("name: String", |skill| text(&skill.name)),
    ("description: String", |skill| text(&skill.description)),
    ("path: String", |skill| text(&skill.path)),
    ("directory: String", |skill| text(&skill.directory)),
    ("body: Body", |skill| match &skill.text {
        None => variant(0, []),
        Some(body) => variant(1, [text(body)]),
    }),
];

pub const INSTRUCTIONS: Contract<Request, Reply> = Contract {
    modules: |source| {
        vec![
            host::module("pank/instructions", SOURCE),
            host::module("instructions", source),
            host::module("pank_entry", ENTRY),
        ]
    },
    request: super::Request::Instructions,
    reply: std::marker::PhantomData,
};

pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::variants(
        module,
        "Order",
        &[("Order", &["global: List(String)", "project: List(String)"])],
    )?;
    schema::variants(
        module,
        "Body",
        &[("Reference", &[]), ("Inline", &["String"])],
    )?;
    schema::record(module, "Skill", SKILL)?;
    schema::variants(
        module,
        "SelectedSkill",
        &[("SelectedSkill", &["path: String", "prompt: String"])],
    )
}

fn record(item: &Value) -> Result<(usize, &[Value]), String> {
    let Value::Record(record) = item else {
        let reason = "Expected an instructions record".into();
        return Err(reason);
    };
    Ok((record.shape.index, &record.fields))
}

fn source(item: &Value) -> Result<String, String> {
    let Value::Text(name) = item else {
        let reason = "Expected an instruction source name".into();
        return Err(reason);
    };
    let source = name.to_string();
    Ok(source)
}

fn selected_skill(item: &Value) -> Result<SelectedSkill, String> {
    let (0, [Value::Text(path), Value::Text(prompt)]) = record(item)? else {
        let reason = "Expected SelectedSkill(path, prompt)".into();
        return Err(reason);
    };
    if path.trim().is_empty() || prompt.trim().is_empty() {
        let reason = "SelectedSkill path and prompt cannot be blank".into();
        return Err(reason);
    }
    Ok(SelectedSkill {
        path: path.to_string(),
        prompt: prompt.to_string(),
    })
}

pub(super) fn answer(
    program: &run::Program,
    modules: &[Module],
    request: Request,
) -> Result<Reply, String> {
    match request {
        Request::Order => {
            let input = Value::Boolean(true);
            let reply = boundary::enter(program, modules, "order", input)?;
            let (0, [Value::List(global), Value::List(project)]) = record(&reply)? else {
                let reason = "Expected Order(global, project)".into();
                return Err(reason);
            };
            let global = run::items(global)
                .map(source)
                .collect::<Result<Vec<_>, _>>()?;
            let project = run::items(project)
                .map(source)
                .collect::<Result<Vec<_>, _>>()?;
            let order = Order { global, project };
            let output = Reply::Order(order);
            Ok(output)
        }
        Request::Skills { items, excluded } => {
            let encoded_skills = items.iter().map(|skill| schema::encode(skill, SKILL));
            let skills = run::list(encoded_skills, None);
            let encoded_excluded = excluded.iter().map(|name| text(name));
            let excluded = run::list(encoded_excluded, None);
            let fields = [skills, excluded].into();
            let input = Value::Tuple(fields);
            let reply = boundary::enter(program, modules, "skills", input)?;
            let Value::List(selected) = reply else {
                let reason = "Expected List(SelectedSkill)".into();
                return Err(reason);
            };
            let skills = run::items(&selected)
                .map(selected_skill)
                .collect::<Result<Vec<_>, _>>()?;
            let output = Reply::Skills(skills);
            Ok(output)
        }
    }
}
