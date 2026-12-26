use crate::{hooks, modules::Extension, sessions};
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("handoff.scm: {0}")]
    Policy(&'static str),
    #[error(transparent)]
    Sessions(#[from] sessions::Error),
}

pub async fn prompt(
    (root, project): (&Path, &str),
    handoff: &Path,
    id: &str,
    message: &str,
) -> Result<String, Error> {
    sessions::find(root, project, id).await?;
    let file = Some(handoff);
    let args = [id, message];
    let missing = Error::Policy("missing reference prompt");
    hooks::policy(file, Extension::Handoff, "reference-prompt", &args)
        .await
        .map_err(Error::Policy)?
        .filter(|text| !text.trim().is_empty())
        .ok_or(missing)
}
