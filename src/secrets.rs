use crate::{auth, config};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, env, fs, io, os::unix::fs::DirBuilderExt as _, path};

type Keys = BTreeMap<String, String>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Cannot read or save authentication credentials")]
    Auth(#[from] auth::Error),
    #[error("Cannot locate API key storage")]
    Home(#[from] env::VarError),
    #[error("API key names and values must be non-empty printable ASCII without spaces")]
    Invalid,
    #[error("Cannot access API key storage")]
    Io(#[from] io::Error),
    #[error("Authentication credentials are in use. Try again shortly.")]
    Lock(#[from] fs::TryLockError),
    #[error("Expected api_keys in auth.json to map names to keys")]
    Saved(serde_json::error::Category),
    #[error("API key task failed")]
    Task(#[from] tokio::task::JoinError),
    #[error("The environment key is not valid text")]
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Environment,
    Missing,
    Saved,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Status {
    pub name: String,
    pub saved: bool,
    pub source: Source,
}

struct Credentials {
    fields: Map<String, Value>,
    keys: Keys,
}

fn validate(text: &str) -> Result<(), Error> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(Error::Invalid);
    }
    Ok(())
}

fn exported(variable: &str) -> Result<Option<String>, Error> {
    let Some(value) = config::secret(variable) else {
        return Ok(None);
    };
    let text = value.to_str().ok_or(Error::Text)?;
    let filled = (!text.trim().is_empty()).then(|| text.to_owned());
    Ok(filled)
}

fn read(file: &path::Path) -> Result<Option<Vec<u8>>, Error> {
    match fs::read(file) {
        Ok(data) => {
            let bytes = Some(data);
            Ok(bytes)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            tracing::trace!(%error);
            Ok(None)
        }
        Err(error) => {
            let failure = Error::Io(error);
            Err(failure)
        }
    }
}

fn credentials(file: &path::Path) -> Result<Credentials, Error> {
    let mut fields: Map<String, Value> = match read(file)? {
        Some(data) => auth::decode_json(&data)?,
        None => Map::new(),
    };
    let keys = match fields.remove(auth::API_KEYS) {
        Some(value) => serde_json::from_value(value).map_err(|error| {
            let category = error.classify();
            Error::Saved(category)
        })?,
        None => Keys::new(),
    };
    Ok(Credentials { fields, keys })
}

fn available<'keys>(keys: &'keys Keys, name: &str) -> Option<&'keys String> {
    keys.get(name).filter(|text| !text.trim().is_empty())
}

#[tracing::instrument(skip_all)]
pub async fn find(variable: &str) -> Result<Option<String>, Error> {
    let environment = exported(variable)?;
    if environment.is_some() {
        return Ok(environment);
    }
    let name = variable.to_owned();
    tokio::task::spawn_blocking(move || {
        let file = config::credentials()?;
        let saved = credentials(&file)?.keys;
        let value = available(&saved, &name).cloned();
        if let Some(key) = &value {
            validate(key)?;
        }
        Ok(value)
    })
    .await?
}

fn status(name: String, keys: &Keys) -> Result<Status, Error> {
    let saved = keys.contains_key(&name);
    let source = if exported(&name)?.is_some() {
        Source::Environment
    } else if available(keys, &name).is_some() {
        Source::Saved
    } else {
        Source::Missing
    };
    Ok(Status {
        name,
        saved,
        source,
    })
}

fn statuses(names: Vec<String>) -> Result<Vec<Status>, Error> {
    let file = config::credentials()?;
    let keys = credentials(&file)?.keys;
    names.into_iter().map(|name| status(name, &keys)).collect()
}

#[tracing::instrument(skip_all)]
pub async fn list(names: Vec<String>) -> Result<Vec<Status>, Error> {
    tokio::task::spawn_blocking(move || statuses(names)).await?
}

fn change(credentials: Credentials, name: String, value: Option<String>) -> Option<String> {
    let Credentials {
        mut fields,
        mut keys,
    } = credentials;
    match value {
        Some(key) => {
            keys.insert(name, key);
        }
        None => {
            keys.remove(&name)?;
        }
    }
    let entries = keys
        .into_iter()
        .map(|(variable, key)| (variable, Value::String(key)))
        .collect();
    let field = auth::API_KEYS.to_owned();
    let api_keys = Value::Object(entries);
    fields.insert(field, api_keys);
    let content = Value::Object(fields).to_string();
    Some(content)
}

fn save(name: String, value: Option<String>) -> Result<(), Error> {
    let file = config::credentials()?;
    let directory = file.parent().ok_or(auth::Error::Credentials)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    let guard = fs::File::open(directory)?;
    guard.try_lock()?;
    let stored = credentials(&file)?;
    if let Some(content) = change(stored, name, value) {
        let bytes = content.as_bytes();
        auth::persist_bytes(&file, bytes)?;
    }
    drop(guard);
    Ok(())
}

#[tracing::instrument(skip_all)]
pub async fn update(name: String, value: Option<String>) -> Result<(), Error> {
    validate(&name)?;
    if let Some(key) = &value {
        validate(key)?;
    }
    tokio::task::spawn_blocking(move || save(name, value)).await?
}
