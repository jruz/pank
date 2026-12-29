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
    #[error("Expected a nonempty account name")]
    InvalidName,
    #[error("Cannot access account credentials")]
    Io(#[from] io::Error),
    #[error("Account credentials are in use; retry shortly: {0}")]
    Lock(#[from] fs::TryLockError),
    #[error("Expected accounts in auth.json to map names to credentials")]
    Saved,
    #[error("Unknown account {0}")]
    Unknown(String),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct AccountName(String);

pub enum Availability {
    Available {
        active: AccountName,
        saved: Vec<AccountName>,
    },
    Unavailable,
}

struct Store {
    active: AccountName,
    current: Tokens,
    saved: BTreeMap<String, Tokens>,
}

pub fn name(value: &str) -> Result<AccountName, Error> {
    if value.trim().is_empty() {
        return Err(Error::InvalidName);
    }
    let owned = value.to_owned();
    let account = AccountName(owned);
    Ok(account)
}

#[must_use]
pub fn as_str(account: &AccountName) -> &str {
    &account.0
}

fn identify(current: &Tokens, saved: &BTreeMap<String, Tokens>) -> Result<AccountName, Error> {
    let id = auth::account(current)?;
    let owners = saved
        .iter()
        .map(|(key, tokens)| {
            let owner = auth::account(tokens)?;
            let account = name(key)?;
            Ok((owner, account))
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let distinct = owners
        .iter()
        .map(|(owner, _)| owner)
        .collect::<BTreeSet<_>>();
    if distinct.len() != owners.len() {
        return Err(Error::Duplicate);
    }
    let active = owners.into_iter().find(|(owner, _)| *owner == id);
    active.map(|(_, account)| account).ok_or(Error::Active)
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

fn switch(store: Store, target: &AccountName) -> Result<Tokens, Error> {
    let Store {
        active,
        mut current,
        mut saved,
    } = store;
    let keys = current.remove(auth::API_KEYS);
    saved.insert(active.0, current);
    let unknown = || {
        let requested = target.0.clone();
        Error::Unknown(requested)
    };
    let mut selected = saved.get(&target.0).cloned().ok_or_else(unknown)?;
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

pub fn list() -> Result<Availability, Error> {
    let file = config::credentials()?;
    let data = match fs::read(file) {
        Ok(data) => data,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            tracing::trace!(%error);
            return Ok(Availability::Unavailable);
        }
        Err(error) => {
            let failure = Error::Io(error);
            return Err(failure);
        }
    };
    let Some(store) = parse(&data)? else {
        return Ok(Availability::Unavailable);
    };
    let saved = store
        .saved
        .into_keys()
        .map(|key| name(&key))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Availability::Available {
        active: store.active,
        saved,
    })
}

pub fn select(target: &AccountName) -> Result<(), Error> {
    let file = config::credentials()?;
    let guard = lock(&file)?;
    let data = fs::read(&file)?;
    let store = parse(&data)?.ok_or(Error::Saved)?;
    let tokens = switch(store, target)?;
    let content = Value::Object(tokens).to_string();
    let bytes = content.as_bytes();
    auth::persist_bytes(&file, bytes)?;
    drop(guard);
    Ok(())
}
