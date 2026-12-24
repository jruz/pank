use crate::{config, runtime};
use crate::{roles, workers::pool as workers};
use std::{env, path};
use tokio::sync::mpsc;

pub struct Parent {
    pub launch: workers::Launch,
    pub roles: roles::Roles,
}

pub struct Turn {
    pub actions: mpsc::Receiver<runtime::Action>,
    pub delegation: Option<runtime::Delegation>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Config(#[from] env::VarError),
    #[error("Parent dropped the delegation reply")]
    Disconnected,
    #[error(transparent)]
    Worker(#[from] workers::Error),
}

pub fn finish<T, E, F>(
    result: Result<T, E>,
    cleanup: Result<(), F>,
    combine: fn(Box<E>, Box<E>) -> E,
) -> Result<T, E>
where
    F: Into<E>,
{
    match (result, cleanup) {
        (outcome, Ok(())) => outcome,
        (Ok(_), Err(error)) => {
            let failure = error.into();
            Err(failure)
        }
        (Err(first), Err(second)) => {
            let original = Box::new(first);
            let error = second.into();
            let later = Box::new(error);
            let both = combine(original, later);
            Err(both)
        }
    }
}

pub fn parent(
    roles: roles::Roles,
    client: &reqwest::Client,
    port: Option<u16>,
    handlers: &path::Path,
    instructions: &path::Path,
) -> Result<Parent, Error> {
    let launch = workers::Launch {
        client: client.clone(),
        port,
        handlers: handlers.to_owned(),
        instructions: instructions.to_owned(),
        root: config::directory()?.join("subagents"),
    };
    let parent = Parent { launch, roles };
    Ok(parent)
}

pub fn append_notices(conversation: &mut crate::context::Conversation) {
    if !conversation.pending_notices.is_empty() {
        let index = conversation.history.len();
        conversation.notice_starts.insert(index);
    }
    for notice in &conversation.pending_notices {
        let item = serde_json::json!({"role":"developer","content":notice});
        conversation.history.push(item);
    }
}

#[must_use]
pub fn turn(parent: &Parent) -> Turn {
    let (sender, actions) = mpsc::channel(1);
    let delegation = (!parent.roles.is_empty()).then(|| runtime::Delegation {
        roles: parent.roles.keys().cloned().collect(),
        sender,
    });
    Turn {
        actions,
        delegation,
    }
}

pub fn dispatch(
    parent: &Parent,
    pool: &mut workers::Pool,
    (raw, limit, reply): runtime::Action,
) -> Result<(), Error> {
    let response = workers::dispatch(pool, &parent.launch, &parent.roles, &raw, limit)
        .map_err(|error| format!("Tool failed: {error}"));
    if let Err(message) = reply.send(response) {
        let bytes = match message {
            Ok(text) | Err(text) => text.len(),
        };
        tracing::debug!(bytes, "Parent disconnected");
        return Err(Error::Disconnected);
    }
    Ok(())
}
