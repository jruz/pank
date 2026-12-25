use crate::{
    diagnostics::{self, Failure},
    events::{self, Emitter, Event},
    transport,
};
use reqwest::header;
use serde_json::Value;
use std::{collections::BTreeMap, time::Duration};
use tokio::{task, time};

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

struct Reply {
    body: Value,
    retry_after: Option<u64>,
    status: reqwest::StatusCode,
}

pub struct Pending {
    client: Option<reqwest::Client>,
    local_port: Option<u16>,
    tasks: BTreeMap<String, task::AbortHandle>,
}

#[must_use]
pub const fn new(local_port: Option<u16>) -> Pending {
    Pending {
        client: None,
        local_port,
        tasks: BTreeMap::new(),
    }
}

fn failure(error: &Error) -> Failure {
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

fn retry_after(headers: &header::HeaderMap) -> Option<u64> {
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

async fn request(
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
    let response = transport::send(client, local_port, &fetch.transport, request).await?;
    let status = response.status();
    let headers = response.headers();
    let delay = retry_after(headers);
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

fn answered(key: String, result: Result<Reply, Error>) -> Event {
    match result {
        Ok(reply) => {
            let rejected = (!reply.status.is_success()).then_some(Failure::Http);
            let status = reply.status.as_u16();
            Event::Response {
                body: reply.body,
                failure: rejected.map(diagnostics::failure_name),
                key,
                retry_after: reply.retry_after,
                status: Some(status),
            }
        }
        Err(error) => {
            let kind = failure(&error);
            let name = diagnostics::failure_name(kind);
            diagnostics::handler("fetch", name);
            Event::Response {
                body: Value::Null,
                failure: Some(name),
                key,
                retry_after: None,
                status: None,
            }
        }
    }
}

fn client(pending: &mut Pending) -> Result<reqwest::Client, Error> {
    if let Some(existing) = &pending.client {
        let shared = existing.clone();
        return Ok(shared);
    }
    let policy = reqwest::redirect::Policy::none();
    let created = reqwest::Client::builder()
        .redirect(policy)
        .timeout(TIMEOUT)
        .build()?;
    let shared = created.clone();
    pending.client = Some(shared);
    Ok(created)
}

fn replace(pending: &mut Pending, key: String, work: impl Future<Output = ()> + Send + 'static) {
    pending.tasks.retain(|_, task| !task.is_finished());
    let task = tokio::spawn(work).abort_handle();
    if let Some(previous) = pending.tasks.insert(key, task) {
        previous.abort();
    }
}

pub fn exchange(
    pending: &mut Pending,
    fetch: Fetch,
) -> Result<impl Future<Output = Event> + Send + use<>, Error> {
    let http = client(pending)?;
    let local_port = match fetch.route {
        Route::Direct => None,
        Route::Provider => pending.local_port,
    };
    let work = async move {
        let result = request(&http, local_port, &fetch).await;
        answered(fetch.key, result)
    };
    Ok(work)
}

pub fn fetch(pending: &mut Pending, source: &Emitter, fetch: Fetch) -> Result<(), Error> {
    let emitter = source.clone();
    let key = fetch.key.clone();
    let response = exchange(pending, fetch)?;
    replace(pending, key, async move {
        let event = response.await;
        events::emit(&emitter, &event);
    });
    Ok(())
}

pub fn timer(pending: &mut Pending, source: &Emitter, key: String, delay: Duration) {
    let emitter = source.clone();
    let name = key.clone();
    let event = Event::Timer { key: name };
    replace(pending, key, async move {
        time::sleep(delay).await;
        events::emit(&emitter, &event);
    });
}
