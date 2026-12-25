use crate::{instructions, provider};
use std::collections;
use steel::rvals;

pub type Roles = collections::BTreeMap<String, Role>;

#[derive(Clone)]
pub struct Role {
    pub context: Option<u32>,
    pub profile: instructions::Profile,
    pub provider: provider::Provider,
    pub tools: collections::BTreeSet<String>,
}

struct Definition {
    model: String,
    profile: instructions::Profile,
    tools: collections::BTreeSet<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Config(String),
    #[error("Duplicate subagent role: {0}")]
    Duplicate(String),
    #[error("Missing or invalid subagent field: {0}")]
    Field(&'static str),
    #[error("Invalid subagent model: {0}")]
    Model(provider::Error),
    #[error("Expected subagents to be a list of roles with name, system-prompt and model")]
    Shape,
    #[error("Unknown field '{key}' for subagent role '{role}'")]
    UnknownField { key: String, role: String },
}

fn tools(value: &rvals::SteelVal) -> Result<collections::BTreeSet<String>, Error> {
    let rvals::SteelVal::ListV(names) = value else {
        let error = Error::Field("tools");
        return Err(error);
    };
    let mut keys = collections::BTreeSet::new();
    for name in names.iter() {
        let rvals::SteelVal::StringV(text) = name else {
            let error = Error::Field("tools");
            return Err(error);
        };
        let key = text.to_string();
        if key.trim().is_empty() || !keys.insert(key) {
            let error = Error::Field("tools");
            return Err(error);
        }
    }
    Ok(keys)
}

fn scope(value: &rvals::SteelVal) -> Result<Option<instructions::Scope>, Error> {
    if let rvals::SteelVal::BoolV(load) = value {
        let global = load.then_some(instructions::Scope::All);
        return Ok(global);
    }
    if let rvals::SteelVal::StringV(text) = value
        && text.as_str() == "project"
    {
        let project = Some(instructions::Scope::Project);
        return Ok(project);
    }
    let error = Error::Field("load-agents-md");
    Err(error)
}

fn fields(
    data: &rvals::SteelVal,
) -> Result<collections::BTreeMap<String, &rvals::SteelVal>, Error> {
    let rvals::SteelVal::ListV(entries) = data else {
        return Err(Error::Shape);
    };
    let mut result = collections::BTreeMap::new();
    for entry in entries.iter() {
        let rvals::SteelVal::ListV(pair) = entry else {
            return Err(Error::Shape);
        };
        let mut iter = pair.iter();
        let (Some(rvals::SteelVal::SymbolV(name)), Some(value), None) =
            (iter.next(), iter.next(), iter.next())
        else {
            return Err(Error::Shape);
        };
        let key = name.to_string();
        if result.insert(key, value).is_some() {
            return Err(Error::Shape);
        }
    }
    Ok(result)
}

fn decode(entry: &rvals::SteelVal) -> Result<(String, Definition), Error> {
    let mut values = fields(entry)?;
    let missing_scope = Error::Field("load-agents-md");
    let selected = values.remove("load-agents-md").ok_or(missing_scope)?;
    let agents_md = scope(selected)?;
    let missing = Error::Field("tools");
    let list = values.remove("tools").ok_or(missing)?;
    let tools = tools(list)?;
    let mut take = |key| match values.remove(key) {
        Some(rvals::SteelVal::StringV(text)) if !text.trim().is_empty() => {
            let field = text.to_string();
            Ok(field)
        }
        _ => {
            let error = Error::Field(key);
            Err(error)
        }
    };
    let name = take("name")?;
    let prompt = take("system-prompt")?;
    let model = take("model")?;
    if let Some((key, _)) = values.pop_first() {
        let error = Error::UnknownField { role: name, key };
        return Err(error);
    }
    let profile = instructions::Profile { agents_md, prompt };
    let definition = Definition {
        model,
        profile,
        tools,
    };
    Ok((name, definition))
}

fn build<Window>(
    Definition {
        model,
        profile,
        tools,
    }: Definition,
    window: &mut Window,
) -> Result<Role, Error>
where
    Window: FnMut(&provider::Provider) -> Result<Option<u32>, Error>,
{
    let provider = match provider::preset(&model) {
        Ok(settings) => settings,
        Err(reason) => {
            let error = Error::Model(reason);
            return Err(error);
        }
    };
    let role = Role {
        context: window(&provider)?,
        profile,
        provider,
        tools,
    };
    Ok(role)
}

pub fn parse<Window>(value: &rvals::SteelVal, mut window: Window) -> Result<Roles, Error>
where
    Window: FnMut(&provider::Provider) -> Result<Option<u32>, Error>,
{
    let rvals::SteelVal::ListV(entries) = value else {
        return Err(Error::Shape);
    };
    let mut roles = Roles::new();
    for entry in entries.iter() {
        let (name, definition) = decode(entry)?;
        if roles.contains_key(&name) {
            let error = Error::Duplicate(name);
            return Err(error);
        }
        let role = build(definition, &mut window)?;
        roles.insert(name, role);
    }
    Ok(roles)
}
