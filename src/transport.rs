use crate::{auth, config};
use reqwest::header;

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
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Authentication {
    Bearer(String),
    Chatgpt,
    None,
}

#[derive(serde::Deserialize)]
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

fn bearer(variable: &str) -> Result<header::HeaderMap, Error> {
    let token = match config::secret(variable) {
        Ok(value) if !value.trim().is_empty() => value,
        Ok(_) | Err(_) => {
            let name = variable.to_owned();
            let error = Error::Key(name);
            return Err(error);
        }
    };
    let text = format!("Bearer {token}");
    let mut value = header::HeaderValue::from_str(&text)?;
    value.set_sensitive(true);
    let mut headers = header::HeaderMap::new();
    headers.insert(header::AUTHORIZATION, value);
    Ok(headers)
}

async fn headers(
    client: &reqwest::Client,
    transport: &Transport,
    local: bool,
    refresh: bool,
) -> Result<header::HeaderMap, Error> {
    let mut headers = match &transport.authentication {
        _ if local => header::HeaderMap::new(),
        Authentication::None => header::HeaderMap::new(),
        Authentication::Bearer(variable) => bearer(variable)?,
        Authentication::Chatgpt => auth::chatgpt(client, refresh).await?,
    };
    for (name, text) in &transport.headers {
        let bytes = name.as_bytes();
        let key = header::HeaderName::from_bytes(bytes)?;
        let value = header::HeaderValue::from_str(text)?;
        headers.insert(key, value);
    }
    Ok(headers)
}

pub async fn send<Request>(
    client: &reqwest::Client,
    local_port: Option<u16>,
    transport: &Transport,
    request: Request,
) -> Result<reqwest::Response, Error>
where
    Request: Fn(header::HeaderMap) -> reqwest::RequestBuilder,
{
    let local = local_port.is_some();
    let initial = headers(client, transport, local, false).await?;
    let first = request(initial).send().await?;
    let refreshable = !local && matches!(transport.authentication, Authentication::Chatgpt);
    if !refreshable || first.status() != reqwest::StatusCode::UNAUTHORIZED {
        return Ok(first);
    }
    let refreshed = headers(client, transport, local, true).await?;
    let retry = request(refreshed).send().await?;
    Ok(retry)
}
