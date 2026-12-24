use crate::{chat, provider};

#[derive(Default)]
pub struct Measurements {
    pub input: Option<u32>,
    pub quotas: Vec<Quota>,
    pub requests: Vec<Usage>,
}

#[derive(serde::Serialize)]
pub struct Usage {
    cached: Option<u32>,
    input: u32,
    model: String,
    provider: &'static str,
}

#[derive(serde::Serialize)]
pub struct Quota {
    account: &'static str,
    long: Option<chat::Window>,
    provider: &'static str,
    short: Option<chat::Window>,
}

pub fn measure(data: &mut Measurements, owner: &provider::Provider, metrics: &chat::Metrics) {
    let provider = provider::identifier(owner);
    if let Some(usage) = &metrics.usage {
        data.input = Some(usage.input_tokens);
        data.requests
            .retain(|entry| entry.provider != provider || entry.model != owner.model);
        data.requests.push(Usage {
            provider,
            model: owner.model.clone(),
            input: usage.input_tokens,
            cached: usage
                .input_tokens_details
                .as_ref()
                .and_then(|details| details.cached_tokens),
        });
    }
    if metrics.five_hour.is_none() && metrics.weekly.is_none() {
        return;
    }
    let account = provider::label(owner);
    let existing = data
        .quotas
        .iter_mut()
        .find(|quota| quota.provider == provider && quota.account == account);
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
        provider,
        account,
        short: metrics.five_hour.clone(),
        long: metrics.weekly.clone(),
    });
}
