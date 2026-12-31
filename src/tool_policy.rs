use crate::{
    config,
    modules::{self, Extension},
    providers,
};
use pank_gleam::contracts::{
    self,
    tools::{Event, POLICY},
};
use serde_json::Value;
use std::{io, path::Path, sync::Arc};
use tokio::sync::Mutex;

use std::{collections::BTreeMap, path::PathBuf};
static AGENTS: Mutex<BTreeMap<PathBuf, Revision<Agent>>> = {
    const MAP: BTreeMap<PathBuf, Revision<Agent>> = BTreeMap::new();
    Mutex::const_new(MAP)
};

pub type Agent = Arc<Mutex<Policy>>;
pub type Policy = contracts::Feature<Event, Value>;

pub struct Revision<T> {
    active: Option<(String, T)>,
    rejected: Option<(String, String)>,
}

pub const fn empty<T>() -> Revision<T> {
    Revision {
        active: None,
        rejected: None,
    }
}
pub fn location(extension: Extension, file: Option<&Path>) -> PathBuf {
    let name = modules::file(extension);
    if let Some(path) = config::gleam(name) {
        return path.to_owned();
    }
    if config::discover()
        && let Some(file) = file
    {
        return file.with_file_name(name);
    }
    PathBuf::new()
}

pub async fn refresh<T, F, Input>(
    revision: &mut Revision<T>,
    extension: Extension,
    path: &Path,
    prepare: F,
    input: Input,
) -> io::Result<(T, Option<String>)>
where
    T: Clone,
    F: AsyncFn(&str, Input) -> io::Result<T>,
    Input: Copy,
{
    let bundled = modules::source(extension);
    let observed = if path.as_os_str().is_empty() {
        Ok(None)
    } else {
        config::optional(path).await
    };
    let code = match observed {
        Ok(Some(text)) => text,
        Ok(None) => bundled.to_owned(),
        Err(error) => return previous(revision, path, &error, prepare, input, bundled).await,
    };
    if let Some((source, active)) = &revision.active
        && *source == code
    {
        revision.rejected = None;
        return Ok((active.clone(), None));
    }
    if let Some((source, reason)) = &revision.rejected
        && *source == code
        && let Some((_, active)) = &revision.active
    {
        let text = reason.clone();
        return Ok((active.clone(), Some(text)));
    }
    match prepare(&code, input).await {
        Ok(candidate) => {
            let accepted = (code, candidate.clone());
            revision.active = Some(accepted);
            revision.rejected = None;
            Ok((candidate, None))
        }
        Err(error) => {
            let (active, reason) =
                previous(revision, path, &error, prepare, input, bundled).await?;
            if let Some(message) = &reason {
                let rejected = (code, message.clone());
                revision.rejected = Some(rejected);
            }
            Ok((active, reason))
        }
    }
}
async fn previous<T, F, Input>(
    revision: &mut Revision<T>,
    path: &Path,
    error: &io::Error,
    prepare: F,
    input: Input,
    bundled: &str,
) -> io::Result<(T, Option<String>)>
where
    T: Clone,
    F: AsyncFn(&str, Input) -> io::Result<T>,
    Input: Copy,
{
    let reason = format!("{} rejected: {error}", path.display());
    tracing::error!(%reason);
    if revision.active.is_none() {
        let policy = prepare(bundled, input).await?;
        let active = (bundled.to_owned(), policy);
        revision.active = Some(active);
    }
    let Some((_, active)) = &revision.active else {
        let failure = io::Error::other(reason);
        return Err(failure);
    };
    Ok((active.clone(), Some(reason)))
}

pub async fn load(source: &str) -> io::Result<Policy> {
    let mut session = providers::session()?;
    contracts::load(&mut session, &POLICY, source)
        .await
        .map_err(io::Error::other)
}

async fn prepare(source: &str, (): ()) -> io::Result<Agent> {
    let mut policy = load(source).await?;
    for event in [
        Event::Timeout,
        Event::Schedule {
            calls: 0,
            messages: 0,
        },
        Event::Round {
            calls: 0,
            messages: 0,
        },
        Event::Instructions {
            omitted: String::from("[]"),
            prompt: String::new(),
        },
    ] {
        let numeric = matches!(event, Event::Timeout);
        let value = contracts::request(&mut policy, event)
            .await
            .map_err(io::Error::other)?;
        if (numeric && !value.is_u64()) || (!numeric && !value.is_string()) {
            let error = io::Error::other("Invalid agent response");
            return Err(error);
        }
    }
    let policy = Mutex::new(policy);
    let active = Arc::new(policy);
    Ok(active)
}

pub async fn agent(file: Option<&Path>) -> io::Result<(Agent, Option<String>)> {
    let path = location(Extension::Agent, file);
    let key = path.clone();
    let mut slots = AGENTS.lock().await;
    let slot = slots.entry(key).or_insert_with(empty);
    let result = refresh(slot, Extension::Agent, &path, prepare, ()).await;
    drop(slots);
    result
}

pub fn invoke(policy: &Agent, event: Event) -> io::Result<Value> {
    let result = tokio::task::block_in_place(|| {
        futures_executor::block_on(async {
            let mut active = policy.lock().await;
            contracts::request(&mut active, event).await
        })
    });
    result.map_err(io::Error::other)
}
pub async fn request<T>(file: Option<&Path>, event: Event) -> io::Result<T>
where
    T: serde::de::DeserializeOwned,
{
    let (active, _diagnostic) = agent(file).await?;
    let mut policy = active.lock().await;
    let reply = contracts::request(&mut policy, event)
        .await
        .map_err(io::Error::other)?;
    drop(policy);
    serde_json::from_value(reply).map_err(io::Error::other)
}
