use crate::{
    auth,
    diagnostics::{self, Diagnosis, Failure, Stage},
    secrets, silence,
};
use reqwest::header;
use std::time;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Auth(#[from] auth::Error),
    #[error("Invalid provider endpoint {endpoint}: {reason}")]
    Endpoint { endpoint: String, reason: String },
    #[error("Invalid provider header name")]
    HeaderName(#[from] header::InvalidHeaderName),
    #[error("Invalid provider header value")]
    HeaderValue(#[from] header::InvalidHeaderValue),
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    #[error("Set {0} to use this provider")]
    Key(String),
    #[error(transparent)]
    Secret(#[from] secrets::Error),
    #[error(transparent)]
    Silent(#[from] silence::Exceeded),
}

#[derive(Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Authentication {
    Bearer(String),
    Chatgpt,
    Header { name: String, variable: String },
    None,
}

#[derive(Clone, PartialEq, Eq, serde::Deserialize)]
pub struct Transport {
    pub authentication: Authentication,
    pub endpoint: String,
    pub headers: Vec<(String, String)>,
    pub session_headers: Vec<String>,
}

fn parse(endpoint: &str) -> Result<reqwest::Url, Error> {
    reqwest::Url::parse(endpoint).map_err(|error| {
        let reason = error.to_string();
        Error::Endpoint {
            endpoint: endpoint.to_owned(),
            reason,
        }
    })
}

pub fn address(endpoint: &str, local_port: Option<u16>) -> Result<reqwest::Url, Error> {
    let url = parse(endpoint)?;
    let Some(port) = local_port else {
        return Ok(url);
    };
    let origin = format!("http://127.0.0.1:{port}");
    let mut local = parse(&origin)?;
    let path = url.path();
    local.set_path(path);
    let query = url.query();
    local.set_query(query);
    Ok(local)
}

pub async fn available(authentication: &Authentication) -> Result<bool, Error> {
    match authentication {
        Authentication::Bearer(variable) | Authentication::Header { variable, .. } => {
            let key = secrets::find(variable).await?;
            let found = key.is_some();
            Ok(found)
        }
        Authentication::Chatgpt | Authentication::None => Ok(true),
    }
}

async fn secret(variable: &str) -> Result<String, Error> {
    let key = secrets::find(variable).await?;
    key.ok_or_else(|| {
        let name = variable.to_owned();
        Error::Key(name)
    })
}

fn credential(name: header::HeaderName, text: &str) -> Result<header::HeaderMap, Error> {
    let mut value = header::HeaderValue::from_str(text)?;
    value.set_sensitive(true);
    let mut headers = header::HeaderMap::new();
    headers.insert(name, value);
    Ok(headers)
}

async fn bearer(variable: &str) -> Result<header::HeaderMap, Error> {
    let token = secret(variable).await?;
    let text = format!("Bearer {token}");
    credential(header::AUTHORIZATION, &text)
}

async fn keyed(name: &str, variable: &str) -> Result<header::HeaderMap, Error> {
    let bytes = name.as_bytes();
    let key = header::HeaderName::from_bytes(bytes)?;
    let token = secret(variable).await?;
    credential(key, &token)
}

#[must_use]
pub fn local_header(transport: &Transport, name: &str) -> bool {
    if let Authentication::Header {
        name: credential, ..
    } = &transport.authentication
        && name.eq_ignore_ascii_case(credential)
    {
        return false;
    }
    ![
        "authorization",
        "proxy-authorization",
        "cookie",
        "x-api-key",
        "api-key",
        "chatgpt-account-id",
        "host",
    ]
    .iter()
    .any(|key| name.eq_ignore_ascii_case(key))
}

pub async fn headers(
    client: &reqwest::Client,
    transport: &Transport,
    local: bool,
    refresh: bool,
) -> Result<header::HeaderMap, Error> {
    let mut headers = match &transport.authentication {
        _ if local => header::HeaderMap::new(),
        Authentication::None => header::HeaderMap::new(),
        Authentication::Bearer(variable) => bearer(variable).await?,
        Authentication::Chatgpt => auth::chatgpt(client, refresh).await?,
        Authentication::Header { name, variable } => keyed(name, variable).await?,
    };
    for (name, text) in &transport.headers {
        if local && !local_header(transport, name) {
            continue;
        }
        let bytes = name.as_bytes();
        let key = header::HeaderName::from_bytes(bytes)?;
        let value = header::HeaderValue::from_str(text)?;
        headers.insert(key, value);
    }
    Ok(headers)
}

#[must_use]
pub fn retry_after(headers: &header::HeaderMap) -> Option<u32> {
    let value = headers.get(header::RETRY_AFTER)?;
    let bytes = value.as_bytes();
    match serde_json::from_slice(bytes) {
        Ok(seconds) => Some(seconds),
        Err(error) => {
            tracing::debug!(%error);
            None
        }
    }
}

#[must_use]
pub fn rejected(error: &reqwest::Error, stage: Stage) -> Diagnosis {
    let status = error.status().map(|code| code.as_u16());
    Diagnosis {
        failure: diagnostics::network(error),
        stage,
        status,
    }
}

#[must_use]
pub fn diagnose(error: &Error) -> Diagnosis {
    let (failure, stage, status) = match error {
        Error::Auth(auth::Error::Refresh(code)) => {
            let number = code.as_u16();
            let status = Some(number);
            (Failure::Authentication, Stage::Authenticate, status)
        }
        Error::Auth(_) | Error::Key(_) | Error::Secret(_) => {
            (Failure::Authentication, Stage::Authenticate, None)
        }
        Error::Endpoint { .. } | Error::HeaderName(_) | Error::HeaderValue(_) => {
            (Failure::Configuration, Stage::Prepare, None)
        }
        Error::Http(failure) => return rejected(failure, Stage::Send),
        Error::Silent(_) => (Failure::Timeout, Stage::Send, None),
    };
    Diagnosis {
        failure,
        stage,
        status,
    }
}

async fn attempt(
    number: u64,
    request: reqwest::RequestBuilder,
    limit: Option<time::Duration>,
) -> Result<reqwest::Response, Error> {
    let started = time::Instant::now();
    let answering = async { request.send().await.map_err(Error::Http) };
    let result = silence::watch(limit, answering).await;
    let elapsed_seconds = started.elapsed().as_secs_f64();
    match &result {
        Ok(response) => {
            let status = response.status().as_u16();
            tracing::info!(
                event = "attempt_answered",
                attempt = number,
                status,
                elapsed_seconds
            );
        }
        Err(error) => {
            let diagnosis = diagnose(error);
            let failure = diagnostics::failure_name(diagnosis.failure);
            let stage = diagnostics::stage_name(diagnosis.stage);
            tracing::warn!(
                event = "attempt_failed",
                attempt = number,
                stage,
                failure,
                elapsed_seconds
            );
        }
    }
    result
}

pub async fn send<Request>(
    client: &reqwest::Client,
    local_port: Option<u16>,
    transport: &Transport,
    limit: Option<time::Duration>,
    request: Request,
) -> Result<reqwest::Response, Error>
where
    Request: Fn(header::HeaderMap) -> reqwest::RequestBuilder,
{
    let local = local_port.is_some();
    let initial = headers(client, transport, local, false).await?;
    let original = request(initial);
    let first = attempt(1, original, limit).await?;
    let refreshable = !local && matches!(transport.authentication, Authentication::Chatgpt);
    if !refreshable || first.status() != reqwest::StatusCode::UNAUTHORIZED {
        return Ok(first);
    }
    let refreshed = headers(client, transport, local, true).await?;
    let authorized = request(refreshed);
    let retry = attempt(2, authorized, limit).await?;
    Ok(retry)
}
