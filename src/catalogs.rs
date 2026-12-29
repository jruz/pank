use crate::{auth, config};
use pank_gleam::contracts::config::{ModelSpec, SavedCatalog};
use serde_json::Value;
use std::{env, fs, io};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Cannot locate saved models")]
    Home(#[from] env::VarError),
    #[error("invalid saved models for {0}")]
    Invalid(String),
    #[error("Cannot access saved models: {0}")]
    Io(#[from] io::Error),
    #[error("Cannot save {0} models")]
    Save(String),
}

pub fn read(provider: &str) -> Result<Option<String>, Error> {
    let file = config::catalog(provider)?;
    match fs::read_to_string(file) {
        Ok(models) => {
            let saved = Some(models);
            Ok(saved)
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

pub fn save(provider: &str, models: &str) -> Result<(), Error> {
    let directory = config::catalogs()?;
    fs::create_dir_all(directory)?;
    let file = config::catalog(provider)?;
    let bytes = models.as_bytes();
    auth::persist_bytes(&file, bytes).map_err(|error| {
        tracing::error!(%error);
        let name = provider.to_owned();
        Error::Save(name)
    })
}

fn parse_u32(value: &Value) -> Option<u32> {
    match value {
        Value::Number(num) => {
            let count = num.as_u64()?;
            match u32::try_from(count) {
                Ok(parsed) => Some(parsed),
                Err(error) => {
                    tracing::debug!(%error, count, "Saved catalog integer out of range");
                    None
                }
            }
        }
        Value::String(text) => match text.parse::<u32>() {
            Ok(parsed) => Some(parsed),
            Err(error) => {
                tracing::debug!(%error, text, "Saved catalog string not an integer");
                None
            }
        },
        Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => None,
    }
}

fn parse_strings(items: &[Value]) -> Option<Vec<String>> {
    items
        .iter()
        .map(|item| item.as_str().map(str::to_owned))
        .collect()
}

fn parse_property_row(name: String, entries: &[Value]) -> Option<ModelSpec> {
    let mut spec = ModelSpec {
        name,
        context: None,
        maximum: None,
        default_effort: None,
        levels: Vec::new(),
        default_summary: None,
        summaries: Vec::new(),
        default_verbosity: None,
        verbosities: Vec::new(),
        default_tier: None,
        tiers: Vec::new(),
        fast: None,
    };
    for entry in entries {
        let pair = entry.as_array()?;
        let (first, rest) = pair.split_first()?;
        let key = first.as_str()?;
        match key {
            "context" => {
                if let Some(val) = rest.first()
                    && !val.is_null()
                    && val != &Value::Bool(false)
                {
                    let count = parse_u32(val)?;
                    if count == 0 {
                        return None;
                    }
                    spec.context = Some(count);
                }
            }
            "maximum" => {
                spec.maximum = rest.first().and_then(Value::as_str).map(str::to_owned);
            }
            "effort" => {
                spec.default_effort = rest.first().and_then(Value::as_str).map(str::to_owned);
            }
            "levels" => spec.levels = parse_strings(rest)?,
            "reasoning-summary" => {
                spec.default_summary = rest.first().and_then(Value::as_str).map(str::to_owned);
            }
            "summaries" => spec.summaries = parse_strings(rest)?,
            "verbosity" => {
                spec.default_verbosity = rest.first().and_then(Value::as_str).map(str::to_owned);
            }
            "verbosities" => spec.verbosities = parse_strings(rest)?,
            "service-tier" => {
                spec.default_tier = rest.first().and_then(Value::as_str).map(str::to_owned);
            }
            "tiers" => spec.tiers = parse_strings(rest)?,
            _ => {}
        }
    }
    if spec.levels.is_empty() {
        return None;
    }
    Some(spec)
}

fn parse_simple_row(name: String, rest: &[Value]) -> Option<ModelSpec> {
    let (first, tail) = rest.split_first()?;
    let context = if first.is_null() || first == &Value::Bool(false) {
        None
    } else {
        let count = parse_u32(first)?;
        if count == 0 {
            return None;
        }
        Some(count)
    };
    let levels = parse_strings(tail)?;
    if levels.is_empty() {
        return None;
    }
    Some(ModelSpec {
        name,
        context,
        maximum: None,
        default_effort: None,
        levels,
        default_summary: None,
        summaries: Vec::new(),
        default_verbosity: None,
        verbosities: Vec::new(),
        default_tier: None,
        tiers: Vec::new(),
        fast: None,
    })
}

fn parse_row(value: &Value) -> Option<ModelSpec> {
    let items = value.as_array()?;
    let (first, rest) = items.split_first()?;
    let name = first.as_str()?.to_owned();
    let second = rest.first()?;
    if name.trim().is_empty() {
        return None;
    }
    if second.is_array() {
        parse_property_row(name, rest)
    } else {
        parse_simple_row(name, rest)
    }
}

pub fn decode(provider: &str, raw: &str) -> Result<SavedCatalog, Error> {
    let invalid = || {
        let name = provider.to_owned();
        Error::Invalid(name)
    };
    let parsed: Value = serde_json::from_str(raw).map_err(|error| {
        tracing::debug!(%error, %provider, "Malformed saved catalog JSON");
        invalid()
    })?;
    let rows = parsed.as_array().ok_or_else(invalid)?;
    if rows.is_empty() {
        let error = invalid();
        return Err(error);
    }
    let models = rows
        .iter()
        .map(parse_row)
        .collect::<Option<Vec<_>>>()
        .ok_or_else(invalid)?;
    Ok(SavedCatalog {
        provider: provider.to_owned(),
        models,
    })
}

pub async fn load_all() -> Result<Vec<SavedCatalog>, Error> {
    let folder = config::catalogs()?;
    if !tokio::fs::try_exists(&folder).await? {
        let empty = Vec::new();
        return Ok(empty);
    }
    let mut entries = tokio::fs::read_dir(&folder).await?;
    let mut files = Vec::new();
    while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "json")
            && let Some(stem) = path.file_stem().and_then(|stem| stem.to_str())
        {
            let provider = stem.to_owned();
            files.push((provider, path));
        }
    }
    files.sort_by(|left, right| left.0.cmp(&right.0));
    let count = files.len();
    let mut catalogs = Vec::with_capacity(count);
    for (provider, path) in files {
        let raw = crate::local_text::read(&path).await?;
        let catalog = decode(&provider, &raw)?;
        catalogs.push(catalog);
    }
    Ok(catalogs)
}
