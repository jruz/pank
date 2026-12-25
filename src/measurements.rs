use crate::{chat, provider, requests};

#[derive(Default)]
pub struct Measurements {
    pub input: Option<u32>,
    pub quotas: Vec<Quota>,
    pub requests: Vec<Usage>,
    pub restored: bool,
}

#[derive(serde::Serialize)]
pub struct Usage {
    cached: Option<u32>,
    input: Option<u32>,
    missed: bool,
    model: String,
    provider: String,
    restored: bool,
}

#[derive(serde::Serialize)]
pub struct Quota {
    long: Option<chat::Window>,
    provider: String,
    short: Option<chat::Window>,
}

pub fn restore(data: &mut Measurements, input: Option<u32>, records: &[requests::Record]) {
    data.input = input;
    data.restored = true;
    data.requests = records
        .last()
        .into_iter()
        .map(|record| {
            let usage = requests::usage(record);
            Usage {
                cached: usage.as_ref().and_then(requests::cached),
                input: usage.map(|counts| counts.input_tokens),
                missed: requests::missed(records),
                model: record.model.clone(),
                provider: record.provider.clone(),
                restored: true,
            }
        })
        .collect();
}

pub fn answered(data: &mut Measurements, owner: &provider::Provider, metrics: &chat::Metrics) {
    let usage = metrics.usage.as_ref();
    if let Some(counts) = usage {
        data.input = Some(counts.input_tokens);
        data.restored = false;
    }
    let provider::Provider { model, name, .. } = owner;
    data.requests
        .retain(|entry| entry.provider != *name || entry.model != *model);
    for earlier in &mut data.requests {
        earlier.missed = false;
    }
    data.requests.push(Usage {
        cached: usage.and_then(requests::cached),
        input: usage.map(|counts| counts.input_tokens),
        missed: metrics.missed,
        model: owner.model.clone(),
        provider: owner.name.clone(),
        restored: false,
    });
    limits(data, owner, metrics);
}

pub fn expire(data: &mut Measurements, provider: &str) {
    data.quotas.retain(|quota| quota.provider != provider);
}

pub fn limits(data: &mut Measurements, owner: &provider::Provider, metrics: &chat::Metrics) {
    let provider = &owner.name;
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
