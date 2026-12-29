use crate::{
    diagnostics::{self, Failure},
    events::Event,
    exchange::{Reply, failure, request},
};
use serde_json::Value;
use std::time::Duration;
use tokio::time;
pub type Error = crate::exchange::Error;
pub type Fetch = crate::exchange::Fetch;
pub type Route = crate::exchange::Route;

pub struct Pending {
    client: Option<reqwest::Client>,
    local_port: Option<u16>,
}

#[must_use]
pub const fn new(local_port: Option<u16>) -> Pending {
    Pending {
        client: None,
        local_port,
    }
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
    let created = crate::exchange::client()?;
    let shared = created.clone();
    pending.client = Some(shared);
    Ok(created)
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

pub async fn elapsed(key: String, delay: Duration) -> Event {
    time::sleep(delay).await;
    Event::Timer { key }
}
