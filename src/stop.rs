use crate::{
    config, gleam_session,
    modules::{self, Extension},
};
use pank_gleam::contracts::{
    self, Feature,
    stop::{Decision, Reply, Request, STOP_POLICY, Stop},
};
use std::{io, path::Path, sync::OnceLock};
use tokio::sync::Mutex;

static CACHE: OnceLock<Mutex<Option<Cached>>> = OnceLock::new();

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("stop.gleam: {0}")]
    Gleam(#[from] pank_gleam::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("stop.gleam: unexpected reply")]
    Unexpected,
}

struct Cached {
    feature: Feature<Request, Reply>,
    source: String,
}

fn cache() -> &'static Mutex<Option<Cached>> {
    CACHE.get_or_init(|| Mutex::new(None))
}

async fn source(directory: Option<&Path>) -> io::Result<String> {
    let name = modules::file(Extension::Stop);
    if let Some(path) = config::gleam(name) {
        return crate::local_text::read(path).await;
    }
    if config::discover()
        && let Some(root) = directory
    {
        let path = root.join(name);
        if let Some(text) = config::optional(&path).await? {
            return Ok(text);
        }
    }
    let bundled = modules::source(Extension::Stop).to_owned();
    Ok(bundled)
}

async fn call(directory: Option<&Path>, request: Request) -> Result<Reply, Error> {
    let code = source(directory).await?;
    let mut slot = cache().lock().await;
    let unchanged = slot.as_ref().is_some_and(|cached| cached.source == code);
    if !unchanged {
        let worker = std::env::current_exe()?;
        let mut session = gleam_session::shared(&worker);
        let feature = contracts::load(&mut session, &STOP_POLICY, &code).await?;
        *slot = Some(Cached {
            feature,
            source: code,
        });
    }
    let Some(cached) = slot.as_mut() else {
        return Err(Error::Unexpected);
    };
    let reply = contracts::request(&mut cached.feature, request).await?;
    drop(slot);
    Ok(reply)
}

pub async fn reminder(
    directory: Option<&Path>,
    tokens: Option<u32>,
) -> Result<Option<String>, Error> {
    let request = Request::Reminder(tokens);
    let Reply::Reminder(message) = call(directory, request).await? else {
        return Err(Error::Unexpected);
    };
    Ok(message)
}

pub async fn should_notify(directory: Option<&Path>, stop: Stop) -> Result<bool, Error> {
    let request = Request::Notify(stop);
    let Reply::Notify(decision) = call(directory, request).await? else {
        return Err(Error::Unexpected);
    };
    Ok(matches!(decision, Decision::Notify))
}
