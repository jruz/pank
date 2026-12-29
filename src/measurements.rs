use crate::{chat, provider::Provider, requests, status};
use std::{path, sync::Arc};

#[derive(Default)]
pub struct Measurements {
    active: Option<Arc<Selection>>,
    metrics: chat::Metrics,
    quotas: Vec<Quota>,
    requests: Vec<Usage>,
    status: Status,
    turn: Option<Arc<Selection>>,
}

#[derive(Clone, Eq, PartialEq, serde::Serialize)]
struct ModelId(String);

#[derive(Clone, Eq, PartialEq, serde::Serialize)]
struct ProviderId(String);

#[derive(Clone, Eq, PartialEq, serde::Serialize)]
struct Selection {
    model: ModelId,
    provider: ProviderId,
}

#[derive(serde::Serialize)]
struct Usage {
    cached: Option<u32>,
    input: Option<u32>,
    missed: bool,
    #[serde(flatten)]
    owner: Selection,
    sent: Option<u64>,
}

#[derive(serde::Serialize)]
struct Quota {
    long: Option<chat::Window>,
    provider: ProviderId,
    short: Option<chat::Window>,
}

#[derive(Default)]
enum Status {
    Failed(status::Error),
    Pending(Arc<Provider>),
    Ready,
    #[default]
    Unavailable,
}

pub struct Response {
    result: Result<chat::Metrics, status::Error>,
    revision: Arc<Provider>,
}

#[must_use]
pub fn failure(data: &Measurements) -> Option<&status::Error> {
    match &data.status {
        Status::Failed(error) => Some(error),
        Status::Pending(_) | Status::Ready | Status::Unavailable => None,
    }
}

#[must_use]
pub const fn state(data: &Measurements) -> &'static str {
    match data.status {
        Status::Pending(_) => "pending",
        Status::Unavailable => "unavailable",
        Status::Ready => "ready",
        Status::Failed(_) => "failed",
    }
}

fn provider_id(name: &str) -> ProviderId {
    let value = name.to_owned();
    ProviderId(value)
}

fn model_id(name: &str) -> ModelId {
    let value = name.to_owned();
    ModelId(value)
}

fn matches(owner: &Selection, provider: &Provider) -> bool {
    let Provider { name, model, .. } = provider;
    owner.provider.0 == *name && owner.model.0 == *model
}

#[must_use]
pub fn selected(data: &Measurements, provider: &Provider) -> bool {
    data.active
        .as_ref()
        .is_some_and(|owner| matches(owner, provider))
}

pub fn refresh(
    data: &mut Measurements,
    client: reqwest::Client,
    port: Option<u16>,
    provider: Provider,
    directory: path::PathBuf,
) -> futures_util::future::BoxFuture<'static, Response> {
    if !selected(data, &provider) {
        data.metrics = chat::Metrics::default();
        let owner = Arc::new(Selection {
            model: model_id(&provider.model),
            provider: provider_id(&provider.name),
        });
        data.active = Some(owner);
    }
    let revision = Arc::new(provider);
    let pending = Arc::clone(&revision);
    data.status = Status::Pending(pending);
    Box::pin(async move {
        let result = status::fetch(&client, port, &revision, &directory).await;
        Response { result, revision }
    })
}

pub fn receive(data: &mut Measurements, response: Response) {
    let Status::Pending(current) = &data.status else {
        return;
    };
    if !Arc::ptr_eq(current, &response.revision) {
        return;
    }
    data.status = match response.result {
        Err(error) => Status::Failed(error),
        Ok(metrics) if metrics.five_hour.is_some() || metrics.weekly.is_some() => {
            let provider = provider_id(&response.revision.name);
            limits(data, &provider, &metrics);
            Status::Ready
        }
        Ok(_) => Status::Unavailable,
    };
}

#[must_use]
pub fn snapshot(data: &Measurements) -> serde_json::Value {
    serde_json::json!({"requests":data.requests,"quotas":data.quotas})
}

#[must_use]
pub const fn metrics(data: &Measurements) -> &chat::Metrics {
    &data.metrics
}

pub fn reset(data: &mut Measurements) {
    data.metrics = chat::Metrics::default();
    data.requests.clear();
    data.turn = None;
}

pub fn restore(data: &mut Measurements, records: &[requests::Record]) {
    reset(data);
    let Some(record) = records.last() else { return };
    let usage = requests::usage(record);
    let owner = Selection {
        model: model_id(&record.model),
        provider: provider_id(&record.provider),
    };
    let cached = usage.as_ref().and_then(requests::cached);
    data.requests.push(Usage {
        owner,
        cached,
        input: usage.as_ref().and_then(requests::input),
        missed: records.len() > 1 && cached == Some(0),
        sent: record.sent,
    });
}

pub fn begin(data: &mut Measurements, provider: &Provider) {
    data.turn = data
        .active
        .as_ref()
        .filter(|owner| matches(owner, provider))
        .cloned();
}

pub fn answered(data: &mut Measurements, metrics: chat::Metrics) {
    let (Some(active), Some(owner), Some(record)) =
        (&data.active, &data.turn, metrics.cache.last())
    else {
        return;
    };
    if !Arc::ptr_eq(active, owner)
        || record.provider != owner.provider.0
        || record.model != owner.model.0
    {
        return;
    }
    data.requests.retain(|entry| entry.owner != **owner);
    for earlier in &mut data.requests {
        earlier.missed = false;
    }
    let usage = metrics.usage.as_ref();
    data.requests.push(Usage {
        owner: Selection::clone(owner),
        cached: usage.and_then(requests::cached),
        input: usage.and_then(requests::input),
        missed: metrics.missed,
        sent: record.sent,
    });
    let provider = owner.provider.clone();
    limits(data, &provider, &metrics);
    data.metrics = metrics;
}

pub fn expire(data: &mut Measurements, provider: &str) {
    data.quotas.retain(|quota| quota.provider.0 != provider);
}

fn limits(data: &mut Measurements, provider: &ProviderId, metrics: &chat::Metrics) {
    if metrics.five_hour.is_none() && metrics.weekly.is_none() {
        return;
    }
    let existing = data
        .quotas
        .iter_mut()
        .find(|quota| quota.provider == *provider);
    if let Some(quota) = existing {
        if metrics.five_hour.is_some() {
            quota.short.clone_from(&metrics.five_hour);
        }
        if metrics.weekly.is_some() {
            quota.long.clone_from(&metrics.weekly);
        }
        return;
    }
    data.quotas.push(Quota {
        provider: provider.clone(),
        short: metrics.five_hour.clone(),
        long: metrics.weekly.clone(),
    });
}

pub fn usage(
    data: &Measurements,
    provider: &Provider,
) -> Option<pank_gleam::contracts::status::Usage> {
    let entry = data
        .requests
        .iter()
        .find(|entry| matches(&entry.owner, provider))?;
    Some(pank_gleam::contracts::status::Usage {
        input: entry.input,
        cached: entry.cached,
        missed: entry.missed,
    })
}

pub fn windows<'data>(
    data: &'data Measurements,
    provider: &Provider,
) -> (Option<&'data chat::Window>, Option<&'data chat::Window>) {
    let entry = data
        .quotas
        .iter()
        .find(|entry| entry.provider.0 == provider.name);
    (
        entry.and_then(|quota| quota.short.as_ref()),
        entry.and_then(|quota| quota.long.as_ref()),
    )
}
