use crate::{hooks, modules::Extension};
use serde_json::Value;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("interface.scm: {0}")]
    Feedback(&'static str),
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
        Some(crate::context::Compact::Manual) => "context-compact-manual",
        Some(crate::context::Compact::Agent(_)) => "context-compact-agent",
        None => "context-compact-budget",
    };
    let detail = match tokens {
        Some(count) => count.to_string(),
        None => String::new(),
    };
    feedback(directory, event, &detail).await
}

pub async fn oversized(directory: Option<&Path>) -> Result<String, Error> {
    let missing = Error::Feedback("missing context-oversized feedback");
    feedback(directory, "context-oversized", "")
        .await?
        .ok_or(missing)
}

async fn feedback(
    directory: Option<&Path>,
    event: &str,
    detail: &str,
) -> Result<Option<String>, Error> {
    let file = directory.map(|root| root.join("interface.scm"));
    let path = file.as_deref();
    let args = [event, detail];
    hooks::policy(path, Extension::Interface, "feedback", &args)
        .await
        .map_err(Error::Feedback)
}
