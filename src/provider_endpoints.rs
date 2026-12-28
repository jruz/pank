use crate::{auth, config};
use std::{env, fs, io, path};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Cannot locate provider endpoints")]
    Home(#[from] env::VarError),
    #[error("Invalid saved endpoint. Reset the provider endpoint.")]
    Invalid,
    #[error("Cannot access provider endpoint: {0}")]
    Io(#[from] io::Error),
    #[error("Invalid provider name")]
    Name,
    #[error("Cannot save provider endpoint")]
    Save(#[from] auth::Error),
}

fn file(provider: &str) -> Result<path::PathBuf, Error> {
    let valid = provider
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
    if provider.is_empty() || !valid {
        return Err(Error::Name);
    }
    let directory = config::directory()?.join("endpoints");
    let location = directory.join(provider);
    Ok(location)
}

fn base(text: &str) -> Result<reqwest::Url, Error> {
    let (_, authority) = text.split_once("://").ok_or(Error::Invalid)?;
    if authority.starts_with('/') || text.contains(char::is_control) {
        return Err(Error::Invalid);
    }
    let url = reqwest::Url::parse(text).map_err(|error| {
        tracing::debug!(%error);
        Error::Invalid
    })?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    let secure = url.scheme() == "https" || (local && url.scheme() == "http");
    let clean = url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && !text.contains(['@', '\\'])
        && !text.contains(char::is_whitespace);
    if !secure || !clean {
        return Err(Error::Invalid);
    }
    Ok(url)
}

pub fn read(provider: &str) -> Result<Option<String>, Error> {
    let location = file(provider)?;
    match fs::read_to_string(location) {
        Ok(text) => {
            let url = base(&text)?;
            let endpoint = url.to_string();
            let saved = Some(endpoint);
            Ok(saved)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            tracing::debug!(%error, "No saved provider endpoint");
            Ok(None)
        }
        Err(error) => {
            let failure = Error::Io(error);
            Err(failure)
        }
    }
}

pub fn save(provider: &str, text: &str) -> Result<bool, Error> {
    let url = match base(text) {
        Ok(url) => url,
        Err(error) if matches!(error, Error::Invalid) => {
            tracing::debug!(%error, "Rejected provider endpoint");
            return Ok(false);
        }
        Err(error) => return Err(error),
    };
    let location = file(provider)?;
    let directory = location.parent().ok_or(Error::Name)?;
    fs::create_dir_all(directory)?;
    let data = url.as_str().as_bytes();
    auth::persist_bytes(&location, data)?;
    Ok(true)
}

pub fn reset(provider: &str) -> Result<(), Error> {
    let location = file(provider)?;
    match fs::remove_file(location) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            let failure = Error::Io(error);
            Err(failure)
        }
        _ => Ok(()),
    }
}
