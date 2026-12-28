use crate::{instructions, provider};
use std::collections;
use steel::rvals;

pub type Roles = collections::BTreeMap<String, Result<Role, Error>>;

#[derive(Clone)]
pub struct Role {
    pub context: Option<u32>,
    pub name: String,
    pub profile: instructions::Profile,
    pub provider: provider::Provider,
    pub tools: collections::BTreeSet<String>,
}

struct Definition {
    model: rvals::SteelVal,
    profile: instructions::Profile,
    tools: collections::BTreeSet<String>,
}

#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Config(String),
    #[error("Duplicate subagent role: {0}")]
    Duplicate(String),
    #[error("Missing or invalid subagent field: {0}")]
    Field(&'static str),
    #[error("Expected role to be #f or a nonempty role name")]
    Selection,
    #[error("Expected subagents to be a list of roles with name, system-prompt and model")]
    Shape,
    #[error("Unknown subagent role: {0}")]
    Unknown(String),
    #[error("Unknown field '{key}' for subagent role '{role}'")]
    UnknownField { key: String, role: String },
}

pub fn select(roles: &Roles, name: &str) -> Result<Role, Error> {
    let Some(role) = roles.get(name) else {
        let key = name.to_owned();
        let error = Error::Unknown(key);
        return Err(error);
    };
    role.clone()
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

pub fn scope(value: &rvals::SteelVal) -> Result<Option<instructions::Scope>, Error> {
    if let rvals::SteelVal::BoolV(load) = value {
        let global = load.then_some(instructions::Scope::All);
        return Ok(global);
    }
    if let rvals::SteelVal::StringV(text) = value {
        return scope_text(text);
    }
    let error = Error::Field("load-agents-md");
    Err(error)
}

pub fn scope_text(text: &str) -> Result<Option<instructions::Scope>, Error> {
    if text == "project" {
        let project = Some(instructions::Scope::Project);
        return Ok(project);
    }
    if !text.trim().is_empty() {
        let path = std::path::PathBuf::from(text);
        let file = instructions::Scope::File(path);
        let selected = Some(file);
        return Ok(selected);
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

pub fn skill_settings<Field>(mut field: Field) -> Result<crate::skills::Selection, Error>
where
    Field: FnMut(&'static str) -> Result<rvals::SteelVal, Error>,
{
    use crate::skills::{Discovery, Selection};
    let loading = field("load-skills")?;
    let scope = if let rvals::SteelVal::BoolV(enabled) = loading {
        if enabled {
            Discovery::All
        } else {
            Discovery::Disabled
        }
    } else if matches!(loading, rvals::SteelVal::StringV(value) if value.as_str() == "project") {
        Discovery::Project
    } else {
        let error = Error::Field("load-skills");
        return Err(error);
    };
    let rvals::SteelVal::BoolV(disabled) = field("no-skills")? else {
        let error = Error::Field("no-skills");
        return Err(error);
    };
    let rvals::SteelVal::BoolV(inject) = field("inject-skills")? else {
        let error = Error::Field("inject-skills");
        return Err(error);
    };
    let mut list = |key| {
        let invalid = || Error::Field(key);
        let rvals::SteelVal::ListV(items) = field(key)? else {
            let error = invalid();
            return Err(error);
        };
        items
            .iter()
            .map(|item| {
                let rvals::SteelVal::StringV(value) = item else {
                    let error = invalid();
                    return Err(error);
                };
                if value.trim().is_empty() {
                    let error = invalid();
                    return Err(error);
                }
                let text = value.to_string();
                Ok(text)
            })
            .collect::<Result<Vec<_>, _>>()
    };
    let selection = Selection {
        discovery: if disabled { Discovery::Disabled } else { scope },
        paths: list("skills")?,
        excluded: list("exclude-skills")?,
        inject,
    };
    Ok(selection)
}

fn decode(entry: &rvals::SteelVal) -> Result<(String, Definition), Error> {
    let mut values = fields(entry)?;
    let skills = skill_settings(|key| {
        let missing = Error::Field(key);
        values.remove(key).cloned().ok_or(missing)
    })?;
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
    let missing_model = Error::Field("model");
    let model = values.remove("model").ok_or(missing_model)?.clone();
    if let Some((key, _)) = values.pop_first() {
        let error = Error::UnknownField { role: name, key };
        return Err(error);
    }
    let profile = instructions::Profile {
        agents_md,
        prompt,
        skills,
    };
    let definition = Definition {
        model,
        profile,
        tools,
    };
    Ok((name, definition))
}

fn build<Resolve>(
    name: &str,
    Definition {
        model,
        profile,
        tools,
    }: Definition,
    resolve: &mut Resolve,
) -> Result<Role, Error>
where
    Resolve: FnMut(&str, &rvals::SteelVal) -> Result<(provider::Provider, Option<u32>), Error>,
{
    let (provider, context) = resolve(name, &model)?;
    let role = Role {
        context,
        name: name.to_owned(),
        profile,
        provider,
        tools,
    };
    Ok(role)
}

pub fn parse<Resolve>(value: &rvals::SteelVal, mut resolve: Resolve) -> Result<Roles, Error>
where
    Resolve: FnMut(&str, &rvals::SteelVal) -> Result<(provider::Provider, Option<u32>), Error>,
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
        let role = build(&name, definition, &mut resolve);
        roles.insert(name, role);
    }
    Ok(roles)
}
