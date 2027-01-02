use crate::{auth, config};
use base64::Engine as _;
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
    #[error("That name is already in use")]
    DuplicateName,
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
    #[error("Accounts changed. Reopen subscriptions.")]
    Stale,
    #[error("Unknown account {0}")]
    Unknown(String),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct AccountName(String);

#[derive(Clone)]
pub struct Entry {
    pub active: bool,
    pub email: String,
    pub label: String,
    pub owner: String,
}

pub enum Change {
    Logout,
    Rename(String),
    Switch,
}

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

fn identity(tokens: &Tokens) -> Option<Value> {
    let payload = tokens.get("id_token")?.as_str()?.split('.').nth(1)?;
    let bytes = match base64::prelude::BASE64_URL_SAFE_NO_PAD.decode(payload) {
        Ok(bytes) => bytes,
        Err(error) => {
            let category = std::mem::discriminant(&error);
            tracing::trace!(?category, "Invalid identity payload encoding");
            return None;
        }
    };
    let identity: Value = match serde_json::from_slice(&bytes) {
        Ok(identity) => identity,
        Err(error) => {
            let category = error.classify();
            tracing::trace!(?category, "Invalid identity payload JSON");
            return None;
        }
    };
    Some(identity)
}

fn email(identity: &Value) -> Option<&str> {
    let profile = || identity.get("https://api.openai.com/profile")?.get("email");
    let address = identity.get("email").or_else(profile)?.as_str()?;
    if address.chars().any(char::is_control) || address.len() > 320 {
        return None;
    }
    Some(address)
}

fn parse(data: &[u8]) -> Result<Option<Store>, Error> {
    let mut current: Tokens = auth::decode_json(data)?;
    let Some(entries) = current.remove(FIELD) else {
        if !current.contains_key("access_token") {
            return Ok(None);
        }
        auth::account(&current)?;
        let active = name("account-1")?;
        let mut credentials = current.clone();
        credentials.remove(auth::API_KEYS);
        let saved = BTreeMap::from([(active.0.clone(), credentials)]);
        let store = Store {
            active,
            current,
            saved,
        };
        let available = Some(store);
        return Ok(available);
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
    attach_accounts(&mut selected, saved);
    selected.remove(auth::API_KEYS);
    attach_keys(&mut selected, keys);
    Ok(selected)
}

fn attach_accounts(current: &mut Tokens, saved: BTreeMap<String, Tokens>) {
    let entries = saved
        .into_iter()
        .map(|(key, tokens)| (key, Value::Object(tokens)))
        .collect();
    let field = FIELD.to_owned();
    let accounts = Value::Object(entries);
    current.insert(field, accounts);
}

fn attach_keys(current: &mut Tokens, keys: Option<Value>) {
    if let Some(keys) = keys {
        let shared = auth::API_KEYS.to_owned();
        current.insert(shared, keys);
    }
}

fn lock(file: &path::Path) -> Result<fs::File, Error> {
    let parent = file.parent().ok_or(auth::Error::Credentials)?;
    let guard = fs::File::open(parent)?;
    guard.try_lock()?;
    Ok(guard)
}

fn enroll(data: &[u8], mut tokens: Tokens) -> Result<(AccountName, Tokens), Error> {
    let owner = auth::account(&tokens)?;
    let mut current: Tokens = auth::decode_json(data)?;
    let keys = current.remove(auth::API_KEYS);
    let mut saved = match parse(data)? {
        Some(store) => {
            current.remove(FIELD);
            let mut entries = store.saved;
            entries.insert(store.active.0, current);
            entries
        }
        None if current.is_empty() => BTreeMap::new(),
        None => return Err(Error::Saved),
    };
    let mut selected = None;
    for (key, previous) in &saved {
        if auth::account(previous)? == owner {
            selected = Some(key);
            break;
        }
    }
    let label = match selected {
        Some(key) => key.clone(),
        None => (1..=saved.len() + 1)
            .map(|index| format!("account-{index}"))
            .find(|key| !saved.contains_key(key))
            .ok_or(Error::Saved)?,
    };
    let active = name(&label)?;
    let credentials = tokens.clone();
    saved.insert(label, credentials);
    attach_accounts(&mut tokens, saved);
    attach_keys(&mut tokens, keys);
    Ok((active, tokens))
}

pub fn sign_in(tokens: Tokens) -> Result<AccountName, Error> {
    let file = config::credentials()?;
    let parent = file.parent().ok_or(auth::Error::Credentials)?;
    fs::create_dir_all(parent)?;
    let guard = lock(&file)?;
    let data = match fs::read(&file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            tracing::trace!(%error);
            b"{}".to_vec()
        }
        Err(error) => {
            let failure = Error::Io(error);
            return Err(failure);
        }
    };
    let (active, updated) = enroll(&data, tokens)?;
    persist(&file, updated)?;
    drop(guard);
    Ok(active)
}

fn read_store() -> Result<Option<Store>, Error> {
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
    parse(&data)
}

pub fn entries() -> Result<Vec<Entry>, Error> {
    let Some(store) = read_store()? else {
        let entries = Vec::new();
        return Ok(entries);
    };
    store
        .saved
        .into_iter()
        .map(|(label, saved)| {
            let active = label == store.active.0;
            let tokens = if active { &store.current } else { &saved };
            let owner = auth::account(tokens)?;
            let email = match identity(tokens).as_ref().and_then(email) {
                Some(address) => address.to_owned(),
                None => String::new(),
            };
            Ok(Entry {
                active,
                email,
                label,
                owner,
            })
        })
        .collect()
}

fn revise(mut store: Store, selected: &Entry, change: Change) -> Result<Tokens, Error> {
    let entry = store.saved.get(&selected.label).ok_or(Error::Stale)?;
    if auth::account(entry)? != selected.owner {
        return Err(Error::Stale);
    }
    let target = name(&selected.label)?;
    if matches!(change, Change::Switch) {
        return switch(store, &target);
    }
    let keys = store.current.remove(auth::API_KEYS);
    let active_label = store.active.0.clone();
    store.saved.insert(active_label, store.current);
    let removed = store.saved.remove(&target.0).ok_or(Error::Stale)?;
    let mut active = store.active;
    match change {
        Change::Rename(value) => {
            let trimmed = value.trim();
            let new = name(trimmed)?;
            if store.saved.contains_key(&new.0) {
                return Err(Error::DuplicateName);
            }
            let label = new.0.clone();
            store.saved.insert(label, removed);
            if active == target {
                active = new;
            }
        }
        Change::Logout if active == target => {
            if let Some(first) = store.saved.keys().next() {
                active = name(first)?;
            }
        }
        Change::Logout | Change::Switch => {}
    }
    let mut result = if store.saved.is_empty() {
        Tokens::new()
    } else {
        let mut current = store.saved.get(&active.0).ok_or(Error::Stale)?.clone();
        current.remove(auth::API_KEYS);
        attach_accounts(&mut current, store.saved);
        current
    };
    attach_keys(&mut result, keys);
    Ok(result)
}

pub fn change(selected: &Entry, change: Change) -> Result<(), Error> {
    let file = config::credentials()?;
    let guard = lock(&file)?;
    let data = fs::read(&file)?;
    let store = parse(&data)?.ok_or(Error::Stale)?;
    let updated = revise(store, selected, change)?;
    persist(&file, updated)?;
    drop(guard);
    Ok(())
}

pub fn list() -> Result<Availability, Error> {
    let Some(store) = read_store()? else {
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
    persist(&file, tokens)?;
    drop(guard);
    Ok(())
}

fn persist(file: &path::Path, tokens: Tokens) -> Result<(), Error> {
    let content = Value::Object(tokens).to_string();
    let bytes = content.as_bytes();
    auth::persist_bytes(file, bytes)?;
    Ok(())
}
