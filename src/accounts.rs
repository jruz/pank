use crate::{auth, config};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs, io, path,
};

const FIELD: &str = "accounts";

type Tokens = Map<String, Value>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The active login matches no saved account in auth.json")]
    Active,
    #[error(transparent)]
    Auth(#[from] auth::Error),
    #[error("Saved accounts in auth.json must be different logins")]
    Duplicate,
    #[error("Cannot locate account credentials")]
    Home(#[from] env::VarError),
    #[error("Cannot access account credentials")]
    Io(#[from] io::Error),
    #[error("Account credentials are in use; retry shortly: {0}")]
    Lock(#[from] fs::TryLockError),
    #[error("Expected accounts in auth.json to map names to credentials")]
    Saved,
    #[error("Unknown account {0}")]
    Unknown(String),
}

#[derive(serde::Serialize)]
pub struct Accounts {
    active: String,
    names: Vec<String>,
}

struct Store {
    active: String,
    current: Tokens,
    saved: BTreeMap<String, Tokens>,
}

fn identify(current: &Tokens, saved: &BTreeMap<String, Tokens>) -> Result<String, Error> {
    let id = auth::account(current)?;
    let owners = saved
        .iter()
        .map(|(name, tokens)| Ok((auth::account(tokens)?, name)))
        .collect::<Result<Vec<_>, Error>>()?;
    let distinct = owners
        .iter()
        .map(|(owner, _)| owner)
        .collect::<BTreeSet<_>>();
    if distinct.len() != owners.len() {
        return Err(Error::Duplicate);
    }
    let active = owners.into_iter().find(|(owner, _)| *owner == id);
    active.map(|(_, name)| name.clone()).ok_or(Error::Active)
}

fn parse(data: &[u8]) -> Result<Option<Store>, Error> {
    let mut current: Tokens = auth::decode_json(data)?;
    let Some(entries) = current.remove(FIELD) else {
        return Ok(None);
    };
    let saved = serde_json::from_value(entries).map_err(|error| {
        let category = error.classify();
        tracing::error!(?category);
        Error::Saved
    })?;
    let active = identify(&current, &saved)?;
    let store = Some(Store {
        active,
        current,
        saved,
    });
    Ok(store)
}

fn switch(store: Store, name: &str) -> Result<Tokens, Error> {
    let Store {
        active,
        mut current,
        mut saved,
    } = store;
    let keys = current.remove(auth::API_KEYS);
    saved.insert(active, current);
    let unknown = || {
        let requested = name.to_owned();
        Error::Unknown(requested)
    };
    let mut selected = saved.get(name).cloned().ok_or_else(unknown)?;
    auth::required(&selected, "refresh_token")?;
    let entries = saved
        .into_iter()
        .map(|(key, tokens)| (key, Value::Object(tokens)))
        .collect();
    let field = FIELD.to_owned();
    let accounts = Value::Object(entries);
    selected.insert(field, accounts);
    selected.remove(auth::API_KEYS);
    if let Some(keys) = keys {
        let shared = auth::API_KEYS.to_owned();
        selected.insert(shared, keys);
    }
    Ok(selected)
}

fn lock(file: &path::Path) -> Result<fs::File, Error> {
    let parent = file.parent().ok_or(auth::Error::Credentials)?;
    let guard = fs::File::open(parent)?;
    guard.try_lock()?;
    Ok(guard)
}

pub fn list() -> Result<Option<Accounts>, Error> {
    let file = config::credentials()?;
    let data = match fs::read(file) {
        Ok(data) => data,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            tracing::trace!(%error);
            return Ok(None);
        }
        Err(error) => {
            let failure = Error::Io(error);
            return Err(failure);
        }
    };
    let accounts = parse(&data)?.map(|store| Accounts {
        active: store.active,
        names: store.saved.into_keys().collect(),
    });
    Ok(accounts)
}

pub fn select(name: &str) -> Result<(), Error> {
    let file = config::credentials()?;
    let guard = lock(&file)?;
    let data = fs::read(&file)?;
    let store = parse(&data)?.ok_or(Error::Saved)?;
    let tokens = switch(store, name)?;
    let content = Value::Object(tokens).to_string();
    let bytes = content.as_bytes();
    auth::persist_bytes(&file, bytes)?;
    drop(guard);
    Ok(())
}
