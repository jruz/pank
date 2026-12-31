use crate::{instructions, provider, skills};
use pank_gleam::contracts::config::{AgentsMd, Preset, SkillDiscovery, Subagent};
use std::collections;

pub type Roles = collections::BTreeMap<String, Result<Role, Error>>;

#[derive(Clone)]
pub struct Role {
    pub context: std::num::NonZeroU32,
    pub name: String,
    pub profile: instructions::Profile,
    pub provider: provider::Provider,
    pub tools: collections::BTreeSet<String>,
}

#[derive(Clone, Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Config(String),
    #[error("Duplicate subagent role: {0}")]
    Duplicate(String),
    #[error("Missing or invalid subagent field: {0}")]
    Field(&'static str),
    #[error("Unknown subagent role: {0}")]
    Unknown(String),
}

pub fn select(roles: &Roles, name: &str) -> Result<Role, Error> {
    let Some(role) = roles.get(name) else {
        let key = name.to_owned();
        let error = Error::Unknown(key);
        return Err(error);
    };
    role.clone()
}

#[must_use]
pub fn scope_from(value: &AgentsMd) -> Option<instructions::Scope> {
    match value {
        AgentsMd::Disabled => None,
        AgentsMd::All => Some(instructions::Scope::All),
        AgentsMd::Project => Some(instructions::Scope::Project),
        AgentsMd::File(path) => {
            let file = std::path::PathBuf::from(path);
            let scope = instructions::Scope::File(file);
            Some(scope)
        }
    }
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

#[must_use]
pub fn skill_discovery(value: &SkillDiscovery, disabled: bool) -> skills::Discovery {
    if disabled {
        return skills::Discovery::Disabled;
    }
    match value {
        SkillDiscovery::Disabled => skills::Discovery::Disabled,
        SkillDiscovery::All => skills::Discovery::All,
        SkillDiscovery::Project => skills::Discovery::Project,
    }
}

pub fn build<Resolve>(subagents: &[Subagent], mut resolve: Resolve) -> Result<Roles, Error>
where
    Resolve: FnMut(&str, &Preset) -> Result<(provider::Provider, std::num::NonZeroU32), Error>,
{
    let mut roles = Roles::new();
    for entry in subagents {
        if roles.contains_key(&entry.name) {
            let duplicate = entry.name.clone();
            let error = Error::Duplicate(duplicate);
            return Err(error);
        }
        let tools = entry.tools.iter().cloned().collect();
        let profile = instructions::Profile {
            agents_md: scope_from(&entry.load_agents_md),
            prompt: entry.system_prompt.clone(),
            skills: skills::Selection {
                discovery: skill_discovery(&entry.load_skills, entry.no_skills),
                paths: entry.skills.clone(),
                excluded: entry.exclude_skills.clone(),
                inject: entry.inject_skills,
            },
        };
        let built = resolve(&entry.name, &entry.model).map(|(provider, context)| Role {
            context,
            name: entry.name.clone(),
            profile,
            provider,
            tools,
        });
        let key = entry.name.clone();
        roles.insert(key, built);
    }
    Ok(roles)
}
