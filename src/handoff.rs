use crate::{config, events::Trigger, gleam_session, modules, modules::Extension};
use pank_gleam::{
    self as gleam,
    contracts::{
        self,
        context::{self, Decision, Event},
        interface::{self, Event as Feedback},
    },
};
use serde_json::Value;
use std::path::Path;
use tokio::sync::Mutex;

pub const FILE: &str = "context.gleam";
static POLICY: Mutex<Option<Loaded>> = Mutex::const_new(None);
struct Loaded {
    feature: contracts::Feature<Event, Decision>,
    source: String,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("interface.gleam: {0}")]
    Feedback(pank_gleam::Error),
    #[error("context.gleam: {0}")]
    Gleam(#[from] gleam::Error),
    #[error("context.gleam: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("context.gleam: {0}")]
    Policy(&'static str),
}

pub struct Facts<'facts> {
    pub jobs: Vec<u64>,
    pub note: Option<&'facts str>,
    pub session: Option<&'facts str>,
    pub subagents: Value,
}

pub struct Projection {
    pub inline: Option<std::collections::BTreeSet<usize>>,
    pub message: String,
    pub roles: std::collections::BTreeSet<String>,
}

#[must_use]
pub fn session(worker: &Path) -> gleam::Session {
    gleam_session::shared(worker)
}

pub fn decide(
    path: Option<&Path>,
    event: Event,
) -> futures_util::future::BoxFuture<'_, Result<Decision, Error>> {
    let request = request(path, event);
    Box::pin(request)
}

async fn request(path: Option<&Path>, event: Event) -> Result<Decision, Error> {
    let mut current = POLICY.lock().await;
    let source = match config::gleam(FILE).or_else(|| path.filter(|_| config::discover())) {
        Some(file) => config::optional(file).await?,
        None => None,
    };
    let code = match source.as_deref() {
        Some(code) => code,
        None => context::SOURCE,
    };
    if let Some(active) = current.as_mut()
        && active.source == code
    {
        let result = contracts::request(&mut active.feature, event).await?;
        return Ok(result);
    }
    let worker = std::env::current_exe()?;
    let mut session = session(&worker);
    let mut feature = contracts::load(&mut session, &context::POLICY, code).await?;
    let result = contracts::request(&mut feature, event).await?;
    *current = Some(Loaded {
        source: code.to_owned(),
        feature,
    });
    drop(current);
    Ok(result)
}
pub async fn optional(path: Option<&Path>, event: Event) -> Result<Option<String>, Error> {
    match decide(path, event).await? {
        Decision::Text(value) => {
            let text = Some(value);
            Ok(text)
        }
        Decision::Skip => Ok(None),
        Decision::Step(_) | Decision::Projection(..) | Decision::Sizes(..) => {
            let error = Error::Policy("expected text or Skip");
            Err(error)
        }
    }
}
pub async fn prompt(path: Option<&Path>, event: Event) -> Result<String, Error> {
    let missing = Error::Policy("expected non-empty text");
    optional(path, event)
        .await?
        .filter(|value| !value.trim().is_empty())
        .ok_or(missing)
}

pub async fn restriction(
    directory: Option<&Path>,
    provider: &crate::provider::Provider,
    editing: bool,
) -> Result<Option<String>, Error> {
    let source = directory.map(|root| root.join(FILE));
    let path = source.as_deref();
    let event = Event::Support {
        provider: provider.name.clone(),
        model: provider.model.clone(),
        editing,
    };
    optional(path, event).await
}

pub fn size<'item, Items>(items: Items) -> usize
where
    Items: IntoIterator<Item = &'item Value>,
{
    items.into_iter().map(crate::images::text_size).sum()
}

pub async fn due(directory: Option<&Path>, event: Event) -> Result<bool, Error> {
    let source = directory.map(|root| root.join(FILE));
    let path = source.as_deref();
    let reply = decide(path, event).await?;
    if matches!(reply, Decision::Skip) {
        return Ok(false);
    }
    let Decision::Step(context::Step::Compact) = reply else {
        let error = Error::Policy("expected Compact or Skip");
        return Err(error);
    };
    Ok(true)
}

pub async fn projection(directory: Option<&Path>, facts: Facts<'_>) -> Result<Projection, Error> {
    let source = directory.map(|root| root.join(FILE));
    let path = source.as_deref();
    let workers = serde_json::from_value(facts.subagents)?;
    let event = Event::Project {
        session: facts.session.map(str::to_owned),
        note: facts.note.map(str::to_owned),
        workers,
        jobs: facts.jobs,
    };
    let missing = Error::Policy("expected projection");
    selection(path, event).await?.ok_or(missing)
}

pub async fn selection(path: Option<&Path>, event: Event) -> Result<Option<Projection>, Error> {
    match decide(path, event).await? {
        Decision::Skip => Ok(None),
        Decision::Projection(message, roles) => {
            let selected = Some(Projection {
                inline: None,
                message,
                roles,
            });
            Ok(selected)
        }
        Decision::Text(_) | Decision::Step(_) | Decision::Sizes(..) => {
            let error = Error::Policy("expected projection or Skip");
            Err(error)
        }
    }
}

pub async fn notice(
    directory: Option<&Path>,
    trigger: Trigger,
    tokens: Option<u32>,
) -> Result<Option<String>, Error> {
    let event = match trigger {
        Trigger::Handoff => Feedback::Continued(tokens),
        Trigger::Manual => Feedback::Manual(tokens),
        Trigger::Agent => Feedback::Agent(tokens),
        Trigger::Budget => Feedback::Budget(tokens),
    };
    feedback(directory, event).await.map(Some)
}
pub async fn oversized(directory: Option<&Path>) -> Result<String, Error> {
    feedback(directory, Feedback::Oversized).await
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
pub async fn feedback(directory: Option<&Path>, event: Feedback) -> Result<String, Error> {
    let worker = std::env::current_exe()?;
    let mut session = session(&worker);
    let code = source(directory).await?;
    let mut feature = contracts::load(&mut session, &interface::FEEDBACK, &code)
        .await
        .map_err(Error::Feedback)?;
    let message = contracts::request(&mut feature, event)
        .await
        .map_err(Error::Feedback)?;
    Ok(message)
}
