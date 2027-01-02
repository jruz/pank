use base64::Engine as _;
use std::{
    io::Write as _,
    os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _},
    path, time,
};
use tracing::Instrument as _;

pub const API_KEYS: &str = "api_keys";

pub const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
pub const TOKEN_ENDPOINT: &str = "https://auth.openai.com/oauth/token";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{operation}; credential cleanup failed: {cleanup}")]
    Cleanup {
        cleanup: std::io::Error,
        operation: Box<Self>,
    },
    #[error("Cannot determine authentication expiry")]
    Clock(#[from] time::SystemTimeError),
    #[error("Invalid authentication credentials in ~/.config/pank/auth.json")]
    Credentials,
    #[error("Cannot decode authentication credentials")]
    Decode(#[from] base64::DecodeError),
    #[error("Invalid authentication header")]
    Header(#[from] reqwest::header::InvalidHeaderValue),
    #[error("Cannot locate authentication credentials")]
    Home(#[from] std::env::VarError),
    #[error("Authentication request failed")]
    Http,
    #[error("Cannot access authentication credentials")]
    Io(#[from] std::io::Error),
    #[error("Invalid authentication data")]
    Json(serde_json::error::Category),
    #[error("Authentication refresh returned HTTP {0}")]
    Refresh(reqwest::StatusCode),
    #[error("Authentication task failed")]
    Task(#[from] tokio::task::JoinError),
}

#[derive(serde::Deserialize)]
struct Claims {
    #[serde(rename = "https://api.openai.com/auth")]
    auth: Account,
    exp: u64,
}

#[derive(serde::Deserialize)]
struct Account {
    chatgpt_account_id: String,
}

pub fn decode_json<T>(data: &[u8]) -> Result<T, Error>
where
    T: serde::de::DeserializeOwned,
{
    match serde_json::from_slice(data) {
        Ok(value) => Ok(value),
        Err(error) => {
            let kind = error.classify();
            let issue = Error::Json(kind);
            Err(issue)
        }
    }
}

pub fn required<'tokens>(
    tokens: &'tokens serde_json::Map<String, serde_json::Value>,
    field: &str,
) -> Result<&'tokens str, Error> {
    let value = tokens
        .get(field)
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or(Error::Credentials)?;
    Ok(value)
}

fn claims(tokens: &serde_json::Map<String, serde_json::Value>) -> Result<Claims, Error> {
    let token = required(tokens, "access_token")?;
    let payload = token.split('.').nth(1).ok_or(Error::Credentials)?;
    let bytes = base64::prelude::BASE64_URL_SAFE_NO_PAD.decode(payload)?;
    let claims: Claims = decode_json(&bytes)?;
    if claims.auth.chatgpt_account_id.is_empty() {
        return Err(Error::Credentials);
    }
    Ok(claims)
}

pub fn account(tokens: &serde_json::Map<String, serde_json::Value>) -> Result<String, Error> {
    let id = claims(tokens)?.auth.chatgpt_account_id;
    Ok(id)
}

pub fn headers(
    tokens: &serde_json::Map<String, serde_json::Value>,
) -> Result<reqwest::header::HeaderMap, Error> {
    let id = account(tokens)?;
    let access = required(tokens, "access_token")?;
    let mut bearer = reqwest::header::HeaderValue::from_str(&format!("Bearer {access}"))?;
    bearer.set_sensitive(true);
    let mut account = reqwest::header::HeaderValue::from_str(&id)?;
    account.set_sensitive(true);
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(reqwest::header::AUTHORIZATION, bearer);
    headers.insert("ChatGPT-Account-Id", account);
    Ok(headers)
}

pub fn persist_bytes(file: &path::Path, data: &[u8]) -> Result<(), Error> {
    let parent = file.parent().ok_or(Error::Credentials)?;
    let permissions = std::fs::Permissions::from_mode(0o700);
    std::fs::set_permissions(parent, permissions)?;
    let temporary = file.with_extension(format!("{}.tmp", std::process::id()));
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    let result = (|| {
        output.write_all(data)?;
        output.sync_all()?;
        std::fs::rename(&temporary, file)?;
        Ok::<(), Error>(())
    })();
    if let Err(error) = result {
        return match std::fs::remove_file(&temporary) {
            Ok(()) => Err(error),
            Err(cleanup) => {
                let operation = Box::new(error);
                let failure = Error::Cleanup { cleanup, operation };
                Err(failure)
            }
        };
    }
    let directory = std::fs::File::open(parent)?;
    directory.sync_all()?;
    Ok(())
}

async fn persist(
    file: &path::Path,
    tokens: &serde_json::Map<String, serde_json::Value>,
    lock: std::fs::File,
) -> Result<(), Error> {
    let destination = file.to_path_buf();
    let data = match serde_json::to_vec(tokens) {
        Ok(data) => data,
        Err(error) => {
            let kind = error.classify();
            let issue = Error::Json(kind);
            return Err(issue);
        }
    };
    tokio::task::spawn_blocking(move || {
        let result = persist_bytes(&destination, &data);
        drop(lock);
        result
    })
    .await?
}

async fn lock(file: &path::Path) -> Result<std::fs::File, Error> {
    let parent = file.parent().ok_or(Error::Credentials)?;
    let directory = parent.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let guard = std::fs::File::open(directory)?;
        guard.lock()?;
        Ok(guard)
    })
    .await?
}

async fn authorize_serialized(
    client: &reqwest::Client,
    file: &path::Path,
    force: bool,
    endpoint: &str,
) -> Result<reqwest::header::HeaderMap, Error> {
    let guard = lock(file).await?;
    let data = tokio::fs::read(file).await?;
    let stored: serde_json::Map<String, serde_json::Value> = decode_json(&data)?;
    let expiry = claims(&stored)?.exp;
    let now = time::SystemTime::now()
        .duration_since(time::UNIX_EPOCH)?
        .as_secs();
    let tokens = if force || expiry < now + 60 {
        refresh(client, file, stored, endpoint, guard).await?
    } else {
        drop(guard);
        stored
    };
    let values = headers(&tokens)?;
    Ok(values)
}

async fn authorize(
    client: &reqwest::Client,
    file: &path::Path,
    force: bool,
    endpoint: &str,
) -> Result<reqwest::header::HeaderMap, Error> {
    let connection = client.clone();
    let credentials = file.to_path_buf();
    let url = endpoint.to_owned();
    let task = async move {
        let result = authorize_serialized(&connection, &credentials, force, &url).await;
        if let Err(error) = &result {
            tracing::warn!(%error);
        }
        result
    };
    let traced = task.in_current_span();
    tokio::spawn(traced).await?
}

fn unreachable(error: &reqwest::Error, started: time::Instant) -> Error {
    let stage = crate::diagnostics::stage_name(crate::diagnostics::Stage::Authenticate);
    let cause = crate::diagnostics::network(error);
    let failure = crate::diagnostics::failure_name(cause);
    let elapsed_seconds = started.elapsed().as_secs_f64();
    tracing::warn!(event = "refresh_failed", stage, failure, elapsed_seconds);
    Error::Http
}

async fn refresh(
    client: &reqwest::Client,
    file: &path::Path,
    stored: serde_json::Map<String, serde_json::Value>,
    endpoint: &str,
    lock: std::fs::File,
) -> Result<serde_json::Map<String, serde_json::Value>, Error> {
    let token = required(&stored, "refresh_token")?;
    let started = time::Instant::now();
    let response = client
        .post(endpoint)
        .form(&[
            ("grant_type", "refresh_token"),
            ("client_id", CLIENT_ID),
            ("refresh_token", token),
        ])
        .send()
        .await
        .map_err(|error| unreachable(&error, started))?;
    if response.status() != reqwest::StatusCode::OK {
        let status = response.status();
        let error = Error::Refresh(status);
        return Err(error);
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|error| unreachable(&error, started))?;
    let mut fresh: serde_json::Map<String, serde_json::Value> = decode_json(&bytes)?;
    fresh.remove(API_KEYS);
    required(&fresh, "access_token")?;
    let tokens = stored.into_iter().chain(fresh).collect();
    headers(&tokens)?;
    required(&tokens, "refresh_token")?;
    persist(file, &tokens, lock).await?;
    Ok(tokens)
}

#[tracing::instrument(skip_all)]
pub async fn chatgpt(
    client: &reqwest::Client,
    force: bool,
) -> Result<reqwest::header::HeaderMap, Error> {
    let file = crate::config::credentials()?;
    authorize(client, &file, force, TOKEN_ENDPOINT).await
}
