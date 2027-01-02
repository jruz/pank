use crate::{
    diagnostics::{self, Failure},
    transport,
};
use reqwest::header;
use serde_json::Value;
use std::time::Duration;

const LIMIT: usize = 0x0040_0000;
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("Response exceeds 4 MiB")]
    Limit,
    #[error(transparent)]
    Transport(#[from] transport::Error),
}

#[derive(Clone, Copy)]
pub enum Route {
    Direct,
    Provider,
}

pub struct Fetch {
    pub body: Option<String>,
    pub key: String,
    pub route: Route,
    pub transport: transport::Transport,
}

pub struct Reply {
    pub body: Value,
    pub retry_after: Option<u64>,
    pub status: reqwest::StatusCode,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Notice {
    Cards(Option<String>, Vec<pank_gleam::contracts::chat::Node>),
    Fact(String, Value),
    Feedback(String),
    Quotas(String),
    Submit(String),
    Subscriptions(pank_gleam::contracts::accounts::Provider),
    Tool(String),
}
pub fn failure(error: &Error) -> Failure {
    match error {
        Error::Http(cause) => diagnostics::network(cause),
        Error::Json(_) | Error::Limit => Failure::Protocol,
        Error::Transport(cause) => transport::diagnose(cause).failure,
    }
}

fn is_json(headers: &header::HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .is_some_and(|kind| kind.as_bytes().starts_with(b"application/json"))
}

async fn read(mut response: reqwest::Response) -> Result<Value, Error> {
    let headers = response.headers();
    let json = is_json(headers);
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() + chunk.len() > LIMIT {
            return Err(Error::Limit);
        }
        bytes.extend_from_slice(&chunk);
    }
    if json {
        let parsed = serde_json::from_slice(&bytes)?;
        return Ok(parsed);
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let body = Value::String(text);
    Ok(body)
}

pub async fn request(
    client: &reqwest::Client,
    local_port: Option<u16>,
    fetch: &Fetch,
) -> Result<Reply, Error> {
    let url = transport::address(&fetch.transport.endpoint, local_port)?;
    let request = |headers| {
        let target = url.clone();
        match &fetch.body {
            Some(json) => {
                let content = json.clone();
                client
                    .post(target)
                    .headers(headers)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(content)
            }
            None => client.get(target).headers(headers),
        }
    };
    let response = transport::send(client, local_port, &fetch.transport, None, request).await?;
    let status = response.status();
    let headers = response.headers();
    let delay = transport::retry_after(headers).map(u64::from);
    let body = if status.is_success() {
        read(response).await?
    } else {
        Value::Null
    };
    Ok(Reply {
        body,
        retry_after: delay,
        status,
    })
}

pub fn client() -> Result<reqwest::Client, Error> {
    let policy = reqwest::redirect::Policy::none();
    let client = reqwest::Client::builder()
        .redirect(policy)
        .timeout(TIMEOUT)
        .build()?;
    Ok(client)
}
