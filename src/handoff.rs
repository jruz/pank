use crate::{config, live, modules};
use crate::{hooks, modules::Extension};
use pank_gleam::{
    Session,
    contracts::{
        self,
        interface::{self, Event},
    },
};
use serde_json::Value;
use std::path::Path;

static SESSION: std::sync::OnceLock<Session> = std::sync::OnceLock::new();
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("interface.gleam: {0}")]
    Feedback(#[from] pank_gleam::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("usage.scm: {0}")]
    Limit(&'static str),
    #[error("handoff.scm: {0}")]
    Policy(&'static str),
}

#[derive(serde::Serialize)]
pub struct Facts<'facts> {
    pub jobs: Vec<u64>,
    pub note: Option<&'facts str>,
    pub session: Option<&'facts str>,
    pub subagents: Value,
}

#[derive(serde::Deserialize)]
pub struct Projection {
    pub message: String,
    pub roles: std::collections::BTreeSet<String>,
}

pub async fn restriction(
    directory: Option<&Path>,
    provider: &crate::provider::Provider,
    action: &str,
) -> Result<Option<String>, Error> {
    let file = directory.map(|root| root.join("handoff.scm"));
    let path = file.as_deref();
    let args = [provider.name.as_str(), provider.model.as_str(), action];
    hooks::policy(path, Extension::Handoff, "context-support", &args)
        .await
        .map_err(Error::Policy)
}

pub fn size<'item, Items>(items: Items) -> usize
where
    Items: IntoIterator<Item = &'item Value>,
{
    items.into_iter().map(crate::images::text_size).sum()
}

pub async fn due(
    directory: Option<&Path>,
    tokens: u32,
    added: usize,
    window: Option<u32>,
) -> Result<bool, Error> {
    let file = directory.map(|root| root.join("usage.scm"));
    let path = file.as_deref();
    let count = tokens.to_string();
    let bytes = added.to_string();
    let limit = window
        .map(|budget| budget.to_string())
        .into_iter()
        .collect::<String>();
    let args = [count.as_str(), &bytes, &limit];
    let action = hooks::policy(path, Extension::Usage, "context-limit", &args)
        .await
        .map_err(Error::Limit)?;
    Ok(action.as_deref() == Some("handoff"))
}

pub async fn projection(directory: Option<&Path>, facts: &Facts<'_>) -> Result<Projection, Error> {
    let file = directory.map(|root| root.join("handoff.scm"));
    let path = file.as_deref();
    let raw = serde_json::to_string(facts)?;
    let missing = Error::Policy("missing context handoff");
    let result = hooks::policy(path, Extension::Handoff, "context-projection", &[&raw])
        .await
        .map_err(Error::Policy)?
        .ok_or(missing)?;
    let projection: Projection = serde_json::from_str(&result)?;
    if projection.message.trim().is_empty() || projection.roles.is_empty() {
        let error = Error::Policy("empty context projection");
        return Err(error);
    }
    Ok(projection)
}

pub async fn notice(
    directory: Option<&Path>,
    request: Option<crate::context::Compact>,
    tokens: Option<u32>,
) -> Result<Option<String>, Error> {
    let event = match request {
        Some(crate::context::Compact::Manual) => Event::Manual(tokens),
        Some(crate::context::Compact::Agent(_)) => Event::Agent(tokens),
        None => Event::Budget(tokens),
    };
    feedback(directory, event).await.map(Some)
}
pub async fn oversized(directory: Option<&Path>) -> Result<String, Error> {
    feedback(directory, Event::Oversized).await
}

pub fn session(worker: &Path) -> Session {
    SESSION.get_or_init(|| live::session(worker)).clone()
}

async fn source(directory: Option<&Path>) -> Result<String, Error> {
    let name = modules::file(Extension::Interface);
    if let Some(path) = config::gleam(name) {
        let body = tokio::fs::read_to_string(path).await?;
        return Ok(body);
    }
    if config::discover()
        && let Some(root) = directory
    {
        let path = root.join(name);
        if let Some(body) = config::optional(&path).await? {
            return Ok(body);
        }
    }
    let bundled = modules::source(Extension::Interface).to_owned();
    Ok(bundled)
}
pub async fn feedback(directory: Option<&Path>, event: Event) -> Result<String, Error> {
    let worker = std::env::current_exe()?;
    let mut session = session(&worker);
    let code = source(directory).await?;
    let mut feature = contracts::load(&mut session, &interface::FEEDBACK, &code).await?;
    let message = contracts::request(&mut feature, event).await?;
    Ok(message)
}
