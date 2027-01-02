use crate::{chat, provider::Provider, requests, status};
use pank_gleam::contracts::status as display;
use pank_gleam::contracts::status::Cache;
use std::{collections::BTreeMap, sync::Arc};

type Billing = BTreeMap<(String, u64), display::Billable>;

#[derive(Default)]
pub struct Measurements {
    active: Option<Arc<Selection>>,
    balance: Option<String>,
    billing: BTreeMap<String, Billing>,
    metrics: chat::Metrics,
    next_poll: Option<tokio::time::Instant>,
    processed: usize,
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

pub struct LastRequest {
    pub cached: bool,
    pub changed_from: Option<String>,
    pub input: Option<u32>,
    pub sent: Option<u64>,
}

struct Usage {
    cache: Cache,
    cached: bool,
    input: Option<u32>,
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
    result: Result<status::Update, status::Error>,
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

fn select(data: &mut Measurements, provider: &Provider) {
    if !selected(data, provider) {
        data.metrics = chat::Metrics::default();
        data.balance = None;
        let owner = Selection {
            model: model_id(&provider.model),
            provider: provider_id(&provider.name),
        };
        let selection = Arc::new(owner);
        data.active = Some(selection);
    }
}

pub fn refresh(
    data: &mut Measurements,
    client: reqwest::Client,
    port: Option<u16>,
    provider: Provider,
) -> futures_util::future::BoxFuture<'static, Response> {
    select(data, &provider);
    data.next_poll = None;
    let revision = Arc::new(provider);
    let pending = Arc::clone(&revision);
    data.status = Status::Pending(pending);
    Box::pin(async move {
        let result = status::fetch(&client, port, &revision).await;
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
    let report = response.result.and_then(|update| {
        data.next_poll = update.poll.map(|period| {
            let seconds = period.get().into();
            let delay = std::time::Duration::from_secs(seconds);
            tokio::time::Instant::now() + delay
        });
        update.report
    });
    data.status = match report {
        Err(error) => Status::Failed(error),
        Ok(status::Report::Balance(amount)) => {
            data.balance = Some(amount);
            Status::Ready
        }
        Ok(status::Report::Limits(metrics))
            if metrics.five_hour.is_some() || metrics.weekly.is_some() =>
        {
            let provider = provider_id(&response.revision.name);
            limits(data, &provider, &metrics);
            Status::Ready
        }
        Ok(_) => {
            data.balance = None;
            Status::Unavailable
        }
    };
}

#[must_use]
pub const fn next_poll(data: &Measurements) -> Option<tokio::time::Instant> {
    data.next_poll
}

#[must_use]
pub fn balance(data: &Measurements, provider: &Provider) -> Option<String> {
    selected(data, provider)
        .then(|| data.balance.clone())
        .flatten()
}

#[must_use]
pub fn snapshot(data: &Measurements) -> serde_json::Value {
    let requests=data.requests.iter().map(|entry|{
        let cached=match entry.cache{Cache::Unknown=>None,Cache::Measured(value)=>Some(display::counts(value).0),Cache::Miss(_)=>Some(0)};
        serde_json::json!({"cached":cached,"input":entry.input,"missed":matches!(entry.cache,Cache::Miss(_)),"model":entry.owner.model,"provider":entry.owner.provider,"sent":entry.sent})
    }).collect::<Vec<_>>();
    serde_json::json!({"requests":requests,"quotas":data.quotas})
}

#[must_use]
pub const fn metrics(data: &Measurements) -> &chat::Metrics {
    &data.metrics
}

pub fn reset(data: &mut Measurements) {
    data.metrics = chat::Metrics::default();
    data.requests.clear();
    data.billing.clear();
    data.turn = None;
}

pub fn restore(data: &mut Measurements, records: &[requests::Record]) {
    reset(data);
    for (index, record) in records.iter().enumerate() {
        remember(data, record, index > 0);
    }
}

#[must_use]
pub const fn utc_hour_of_week(seconds: u64) -> u64 {
    const THURSDAY: u64 = 3 * 24;
    let hours = seconds.div_euclid(3600);
    (hours + THURSDAY).rem_euclid(7 * 24)
}

#[must_use]
pub fn billable(data: &Measurements, provider: &Provider) -> Vec<display::Billable> {
    match data.billing.get(&provider.name) {
        Some(hours) => hours.values().cloned().collect(),
        None => Vec::new(),
    }
}

fn accumulate(
    data: &mut Measurements,
    record: &requests::Record,
    usage: &requests::Usage,
    sent: u64,
) {
    let cached = requests::cached(usage);
    let written = requests::written(usage);
    let output = requests::output(usage);
    let Some(input) = requests::input(usage) else {
        return;
    };
    let mut deductions = cached.into_iter().chain(written);
    let Some(uncached) = deductions.try_fold(input, u32::checked_sub) else {
        tracing::warn!("Cache counts exceed recorded input");
        return;
    };
    let hour = utc_hour_of_week(sent);
    let provider = record.provider.clone();
    let hours = data.billing.entry(provider).or_default();
    let key = (record.model.clone(), hour);
    let totals = hours.entry(key).or_insert_with(|| display::Billable {
        model: record.model.clone(),
        utc_hour_of_week: hour,
        uncached: 0,
        cached: 0,
        output: 0,
    });
    totals.uncached += u64::from(uncached);
    if let Some(tokens) = cached {
        totals.cached += u64::from(tokens);
    }
    if let Some(tokens) = output {
        totals.output = totals.output.saturating_add(tokens);
    }
}

fn remember(data: &mut Measurements, record: &requests::Record, repeated: bool) {
    let usage = requests::usage(record);
    if let (Some(usage), Some(sent)) = (&usage, record.sent) {
        accumulate(data, record, usage, sent);
    }
    let input = usage.as_ref().and_then(requests::input);
    let cached = usage.as_ref().and_then(requests::cached);
    let owner = Selection {
        model: model_id(&record.model),
        provider: provider_id(&record.provider),
    };
    for entry in &mut data.requests {
        if let Cache::Miss(total) = entry.cache {
            entry.cache = display::zero(total);
        }
    }
    let previous = data
        .requests
        .iter()
        .position(|entry| entry.owner == owner)
        .map(|i| data.requests.swap_remove(i));
    let measured = input.and_then(std::num::NonZeroU32::new).and_then(|total| {
        if cached == Some(0) && repeated && previous.is_some() {
            let miss = Cache::Miss(total);
            return Some(miss);
        }
        display::measure(cached?, total).map(Cache::Measured)
    });
    let cache = match measured {
        Some(value) => value,
        None => previous
            .as_ref()
            .map_or(Cache::Unknown, |entry| entry.cache),
    };
    let written = usage.as_ref().and_then(requests::written);
    data.requests.push(Usage {
        cached: cached > Some(0) || written > Some(0),
        owner,
        input: input.or_else(|| previous.as_ref()?.input),
        cache,
        sent: record.sent,
    });
}

pub fn begin(data: &mut Measurements, provider: &Provider) {
    if data.active.is_none() {
        select(data, provider);
    }
    data.processed = 0;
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
    let current = Arc::ptr_eq(active, owner);
    if record.provider != owner.provider.0 || record.model != owner.model.0 {
        return;
    }
    let provider = owner.provider.clone();
    for item in metrics.cache.iter().skip(data.processed) {
        if item.provider == record.provider && item.model == record.model {
            remember(data, item, metrics.missed);
        }
    }

    data.processed = metrics.cache.len();
    if current {
        limits(data, &provider, &metrics);
        data.metrics = metrics;
    }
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

fn request<'data>(data: &'data Measurements, provider: &Provider) -> Option<&'data Usage> {
    data.requests
        .iter()
        .find(|entry| matches(&entry.owner, provider))
}

pub fn usage(data: &Measurements, provider: &Provider) -> Option<display::Usage> {
    let entry = request(data, provider)?;
    Some(display::Usage {
        input: entry.input,
        cache: entry.cache,
    })
}

#[must_use]
pub fn last_request(data: &Measurements, provider: &Provider) -> Option<LastRequest> {
    let entry = data.requests.last()?;
    let owner = &entry.owner;
    let changed_from =
        (!matches(owner, provider)).then(|| format!("{}/{}", owner.provider.0, owner.model.0));
    Some(LastRequest {
        cached: entry.cached,
        changed_from,
        input: entry.input,
        sent: entry.sent,
    })
}

pub fn usage_fact(data: &Measurements, provider: &Provider) -> serde_json::Value {
    let entry = request(data, provider);
    let (cached, total, missed) = match entry.map(|value| value.cache) {
        Some(Cache::Miss(input)) => (Some(0), Some(input), true),
        Some(Cache::Measured(value)) => {
            let (cached, input) = display::counts(value);
            (Some(cached), Some(input), false)
        }
        None | Some(Cache::Unknown) => (None, None, false),
    };
    serde_json::json!({"input":entry.and_then(|value|value.input),"cached":cached,"cache-input":total,"missed":missed,"sent":entry.and_then(|value|value.sent)})
}

pub fn account(
    published: &serde_json::Map<String, serde_json::Value>,
    provider: &Provider,
) -> Option<String> {
    let value = published.get("account")?;
    if value.get("provider")?.as_str()? != provider.name {
        return None;
    }
    let active = value.get("active")?.as_str()?.to_owned();
    Some(active)
}

fn window(value: &crate::chat::Window, now: Option<u64>) -> display::Window {
    let minutes = value.reset_at.and_then(|reset| {
        let now = now?;
        let minutes = reset.saturating_sub(now).div_ceil(60);
        match i64::try_from(minutes) {
            Ok(count) => Some(count),
            Err(error) => {
                tracing::warn!(%error);
                None
            }
        }
    });
    display::Window {
        used: value.used_percent,
        minutes,
    }
}

pub fn windows(
    data: &Measurements,
    provider: &Provider,
    now: Option<u64>,
) -> (Option<display::Window>, Option<display::Window>) {
    let entry = data
        .quotas
        .iter()
        .find(|entry| entry.provider.0 == provider.name);
    (
        entry
            .and_then(|quota| quota.short.as_ref())
            .map(|w| window(w, now)),
        entry
            .and_then(|quota| quota.long.as_ref())
            .map(|w| window(w, now)),
    )
}

#[cfg(test)]
mod tests {
    use super::{Measurements, answered, begin, snapshot};
    use crate::{chat, provider, requests};
    use serde_json::json;

    fn request(sent: u64, cached: u32) -> requests::Record {
        requests::Record {
            changed: None,
            fast: Some(false),
            fingerprint: None,
            model: "model".into(),
            provider: "test".into(),
            received: None,
            sent: Some(sent),
            thinking_level: "low".into(),
            usage: Some(json!({
                "input_tokens": 100,
                "input_tokens_details": {"cached_tokens": cached}
            })),
        }
    }

    fn expected(sent: u64, cached: u32, missed: bool) -> serde_json::Value {
        json!([{
            "provider": "test", "model": "model", "input": 100_u32,
            "sent": sent, "cached": cached, "missed": missed
        }])
    }

    fn assert_replay(
        data: &mut Measurements,
        metrics: chat::Metrics,
        expected: &serde_json::Value,
    ) {
        let update = metrics.clone();
        answered(data, update);
        let progress = snapshot(data);
        assert_eq!(progress.get("requests"), Some(expected));
        answered(data, metrics);
        assert_eq!(snapshot(data), progress);
    }

    fn assert_hours(
        data: &Measurements,
        provider: &provider::Provider,
        expected: &[(u64, u64, u64, u64)],
    ) {
        let hours = super::billable(data, provider);
        let totals = hours
            .iter()
            .map(|hour| {
                (
                    hour.utc_hour_of_week,
                    hour.uncached,
                    hour.cached,
                    hour.output,
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(totals, expected);
    }

    #[test]
    fn restore_groups_by_original_utc_hour_and_provider() -> Result<(), provider::Error> {
        let provider = provider::preset("test/model:low")?;
        let mut data = Measurements::default();
        let mut peak = request(97 * 3600, 40);
        peak.usage = Some(json!({
            "input_tokens": 100_u32,
            "input_tokens_details": {"cached_tokens": 40_u32, "cache_write_tokens": 10_u32},
            "output_tokens": 21_u64
        }));
        let mut unrelated = peak.clone();
        unrelated.provider = "other".into();
        let records = [
            peak,
            request(265 * 3600, 20),
            request(145 * 3600, 5),
            unrelated,
        ];
        super::restore(&mut data, &records);
        assert_hours(&data, &provider, &[(1, 130, 60, 21), (49, 95, 5, 0)]);
        super::reset(&mut data);
        assert_hours(&data, &provider, &[]);
        Ok(())
    }

    #[test]
    fn progress_and_completion_count_each_request_once_per_turn() -> Result<(), provider::Error> {
        let provider = provider::preset("test/model:low")?;
        let mut data = Measurements::default();
        begin(&mut data, &provider);
        let mut progress = chat::Metrics {
            cache: vec![request(1, 0)],
            missed: true,
            ..chat::Metrics::default()
        };
        let first = expected(1, 0, false);
        let initial = progress.clone();
        assert_replay(&mut data, initial, &first);

        let next = request(2, 0);
        progress.cache.push(next);
        let second = expected(2, 0, true);
        assert_replay(&mut data, progress, &second);

        begin(&mut data, &provider);
        let completion = chat::Metrics {
            cache: vec![request(3, 80)],
            ..chat::Metrics::default()
        };
        let third = expected(3, 80, false);
        assert_replay(&mut data, completion, &third);
        assert_hours(&data, &provider, &[(72, 220, 80, 0)]);
        Ok(())
    }
}
