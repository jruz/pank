use crate::{
    diagnostics::{self, Failure},
    events::{self, Emitter, Event},
    exchange::{Reply, failure, request},
};
use serde_json::Value;
use std::{collections::BTreeMap, time::Duration};
use tokio::{task, time};
pub type Error = crate::exchange::Error;
pub type Fetch = crate::exchange::Fetch;
pub type Route = crate::exchange::Route;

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

pub async fn elapsed(key: String, delay: Duration) -> Event {
    time::sleep(delay).await;
    Event::Timer { key }
}

pub fn timer(pending: &mut Pending, source: &Emitter, key: String, delay: Duration) {
    let emitter = source.clone();
    let name = key.clone();
    replace(pending, key, async move {
        let event = elapsed(name, delay).await;
        events::emit(&emitter, &event);
    });
}
