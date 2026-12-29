use crate::identity;
use std::path;

#[derive(Debug, thiserror::Error)]
pub enum Invalid {
    #[error("Unexpected fields in delegation request")]
    Fields,
    #[error("Invalid delegation request: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Expected a nonempty message up to {0} characters")]
    Message(usize),
    #[error("Expected a nonempty subagent role and workspace")]
    Spawn,
    #[error("Invalid subagent target: {0}")]
    Target(&'static str),
    #[error("Cannot open subagent workspace: {0}")]
    Workspace(#[from] std::io::Error),
}

#[derive(serde::Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Wire {
    Close {
        id: String,
    },
    CloseAll(Fields),
    List(Fields),
    Spawn {
        message: String,
        role: String,
        cwd: String,
    },
    Steer {
        id: String,
        message: String,
    },
    Wait {
        id: String,
    },
}

type Fields = serde_json::Map<String, serde_json::Value>;

pub enum Request {
    Immediate(Action),
    Wait(Target),
}

pub struct RoleName(String);
pub struct Target(String);
pub struct Message(String);

pub enum Action {
    Close {
        id: Target,
    },
    CloseAll,
    List,
    Spawn {
        message: Message,
        role: RoleName,
        cwd: path::PathBuf,
    },
    Steer {
        id: Target,
        message: Message,
    },
}

fn message(text: String, limit: usize) -> Result<Message, Invalid> {
    if text.trim().is_empty() || text.chars().count() > limit {
        let error = Invalid::Message(limit);
        return Err(error);
    }
    let checked = Message(text);
    Ok(checked)
}

fn target(id: &str) -> Result<Target, Invalid> {
    if !identity::uuid(id) {
        let error = Invalid::Target("expected a UUID in xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx form");
        return Err(error);
    }
    let key = id.to_ascii_lowercase();
    let target = Target(key);
    Ok(target)
}

pub async fn request(raw: &str, limit: usize) -> Result<Request, Invalid> {
    let wire = serde_json::from_str(raw)?;
    let action = match wire {
        Wire::Wait { id } => {
            let target = target(&id)?;
            let request = Request::Wait(target);
            return Ok(request);
        }
        Wire::Close { id } => Action::Close { id: target(&id)? },
        Wire::CloseAll(fields) if fields.is_empty() => Action::CloseAll,
        Wire::List(fields) if fields.is_empty() => Action::List,
        Wire::CloseAll(_) | Wire::List(_) => return Err(Invalid::Fields),
        Wire::Steer { id, message: text } => Action::Steer {
            id: target(&id)?,
            message: message(text, limit)?,
        },
        Wire::Spawn {
            role,
            message: text,
            cwd,
        } => {
            if role.trim().is_empty() || cwd.is_empty() {
                return Err(Invalid::Spawn);
            }
            let message = message(text, limit)?;
            let cwd = tokio::fs::canonicalize(cwd).await?;
            let entries = tokio::fs::read_dir(&cwd).await?;
            drop(entries);
            Action::Spawn {
                role: RoleName(role),
                message,
                cwd,
            }
        }
    };
    let request = Request::Immediate(action);
    Ok(request)
}

#[must_use]
pub fn key(target: &Target) -> &str {
    &target.0
}

#[must_use]
pub fn role(name: RoleName) -> String {
    name.0
}

#[must_use]
pub fn text(message: Message) -> String {
    message.0
}
