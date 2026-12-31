use crate::{
    config, extensions, roles, runtime,
    workers::{model, pool as workers},
};
use std::{env, path};
use tokio::sync::mpsc;

pub struct Parent {
    pub context: std::num::NonZeroU32,
    pub launch: model::Launch,
    pub roles: roles::Roles,
    pub tools: Option<std::collections::BTreeSet<String>>,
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
    #[error("config.gleam: {0}")]
    Roles(#[from] roles::Error),
    #[error(transparent)]
    Worker(#[from] model::Error),
}

pub fn configured(
    settings: &mut extensions::Settings,
    client: &reqwest::Client,
    port: Option<u16>,
    handlers: &path::Path,
    instructions: &path::Path,
) -> Result<Parent, Error> {
    let context = extensions::model_details(settings).context;
    let roles = match extensions::role(settings) {
        None => extensions::configured_roles(settings)?,
        Some(_) => roles::Roles::new(),
    };
    let mut parent = parent(roles, context, client, port, handlers, instructions)?;
    parent.launch.edit_strategy = extensions::edit_strategy(settings);
    parent.launch.refresh_min_tokens = extensions::refresh_min_tokens(settings);
    parent.launch.request_retries = extensions::request_retries(settings);
    parent.launch.response_timeout = extensions::response_timeout(settings);
    parent.launch.resume_after_limit = extensions::resume_after_limit(settings);
    parent.tools = extensions::role(settings).map(|named| named.tools.clone());
    Ok(parent)
}

pub fn parent(
    roles: roles::Roles,
    context: std::num::NonZeroU32,
    client: &reqwest::Client,
    port: Option<u16>,
    handlers: &path::Path,
    instructions: &path::Path,
) -> Result<Parent, Error> {
    let directory = config::directory()?;
    let launch = model::Launch {
        edit_strategy: crate::edit::Strategy::All,
        refresh_min_tokens: crate::tools::REFRESH_MIN_TOKENS,
        experiment: None,
        client: client.clone(),
        port,
        request_retries: 0,
        response_timeout: None,
        resume_after_limit: false,
        handlers: handlers.to_owned(),
        instructions: instructions.to_owned(),
        root: crate::sessions::subagents(&directory),
    };
    let parent = Parent {
        context,
        launch,
        tools: None,
        roles,
    };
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
    pool: &mut model::Pool,
    action: runtime::Action,
) -> Result<(), Error> {
    match action {
        runtime::Action::Tool {
            request: crate::delegation::Request::Wait(id),
            reply,
        } => {
            workers::wait(pool, &id, reply);
            Ok(())
        }
        runtime::Action::Tool {
            request: crate::delegation::Request::Immediate(action),
            reply,
        } => {
            let result = workers::dispatch(pool, &parent.launch, &parent.roles, action)
                .map_err(|error| format!("Tool failed: {error}"));
            reply.send(result).map_err(|message| {
                let bytes = match message {
                    Ok(text) | Err(text) => text.len(),
                };
                tracing::debug!(bytes, "Parent disconnected");
                Error::Disconnected
            })
        }
        runtime::Action::Roster { reply } => {
            let rows = workers::roster(pool);
            reply.send(rows).map_err(|rows| {
                tracing::debug!(workers = rows.len(), "Parent disconnected");
                Error::Disconnected
            })
        }
    }
}
