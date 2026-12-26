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
    pub assignment: Option<&'facts str>,
    pub jobs: Vec<u64>,
    pub session: &'facts str,
    pub subagents: Value,
}

pub async fn due(
    directory: Option<&Path>,
    tokens: u32,
    added: &[Value],
    window: Option<u32>,
) -> Result<bool, Error> {
    let file = directory.map(|root| root.join("usage.scm"));
    let path = file.as_deref();
    let count = tokens.to_string();
    let bytes = added
        .iter()
        .map(|item| item.to_string().len())
        .sum::<usize>()
        .to_string();
    let size = window
        .map(|limit| limit.to_string())
        .into_iter()
        .collect::<String>();
    let args = [count.as_str(), &bytes, &size];
    let action = hooks::policy(path, Extension::Usage, "context-limit", &args)
        .await
        .map_err(Error::Limit)?;
    Ok(action.as_deref() == Some("handoff"))
}

pub async fn pointer(directory: Option<&Path>, facts: &Facts<'_>) -> Result<String, Error> {
    let file = directory.map(|root| root.join("handoff.scm"));
    let path = file.as_deref();
    let raw = serde_json::to_string(facts)?;
    let missing = Error::Policy("missing context handoff");
    hooks::policy(path, Extension::Handoff, "context-handoff", &[&raw])
        .await
        .map_err(Error::Policy)?
        .filter(|text| !text.trim().is_empty())
        .ok_or(missing)
}

pub async fn notice(directory: Option<&Path>, session: &str) -> Result<Option<String>, Error> {
    let file = directory.map(|root| root.join("interface.scm"));
    let path = file.as_deref();
    let args = ["context-handoff", session];
    hooks::policy(path, Extension::Interface, "feedback", &args)
        .await
        .map_err(Error::Feedback)
}
