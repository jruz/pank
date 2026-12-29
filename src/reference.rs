use crate::{handoff, sessions};
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Policy(#[from] handoff::Error),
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
    let event = pank_gleam::contracts::context::Event::ReferencePrompt {
        id: id.to_owned(),
        message: message.to_owned(),
    };
    let path = Some(handoff);
    let prompt = handoff::prompt(path, event).await?;
    Ok(prompt)
}
