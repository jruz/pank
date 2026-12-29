use crate::diagnostics::{self, Diagnosis};
use std::time::Duration;
use tokio::time;

const FIRST: u32 = 1000;
const LONGEST: u32 = 30_000;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Retry {
    pub attempt: u32,
    pub cause: Diagnosis,
    pub limit: u32,
    pub until: time::Instant,
}

fn backoff(attempt: u32) -> Result<Duration, getrandom::Error> {
    let doublings = attempt.saturating_sub(1);
    let ceiling = 2_u32
        .saturating_pow(doublings)
        .saturating_mul(FIRST)
        .min(LONGEST);
    let spread = ceiling.div_euclid(4);
    let jitter = getrandom::u32()?.rem_euclid(spread);
    let wait = u64::from(ceiling - jitter);
    let delay = Duration::from_millis(wait);
    Ok(delay)
}

pub fn schedule(
    attempt: u32,
    limit: u32,
    cause: Diagnosis,
    requested: Option<u32>,
) -> Result<Retry, getrandom::Error> {
    let delay = match requested.map(u64::from) {
        Some(seconds) => Duration::from_secs(seconds),
        None => backoff(attempt)?,
    };
    let delay_seconds = delay.as_secs_f64();
    let failure = diagnostics::failure_name(cause.failure);
    let stage = diagnostics::stage_name(cause.stage);
    let status = cause.status;
    tracing::warn!(
        event = "retry_scheduled",
        attempt,
        limit,
        stage,
        failure,
        status,
        delay_seconds
    );
    Ok(Retry {
        attempt,
        cause,
        limit,
        until: time::Instant::now() + delay,
    })
}

fn seconds(retry: &Retry) -> u64 {
    let now = time::Instant::now();
    let remaining = retry.until.saturating_duration_since(now);
    remaining.as_secs() + u64::from(remaining.subsec_millis() > 0)
}

#[must_use]
pub fn next_change(retry: &Retry) -> Option<time::Instant> {
    let later = seconds(retry).checked_sub(1)?;
    let offset = Duration::from_secs(later);
    retry.until.checked_sub(offset)
}

#[must_use]
pub fn fact(agent: Option<&str>, retry: &Retry) -> serde_json::Value {
    serde_json::json!({
        "agent": agent,
        "attempt": retry.attempt,
        "failure": diagnostics::failure_name(retry.cause.failure),
        "limit": retry.limit,
        "seconds": seconds(retry),
        "status": retry.cause.status
    })
}

#[must_use]
pub fn entry(agent: Option<&str>, retry: &Retry) -> pank_gleam::contracts::chat::Retry {
    pank_gleam::contracts::chat::Retry {
        agent: agent.map(str::to_owned),
        attempt: retry.attempt,
        limit: retry.limit,
        seconds: seconds(retry),
        status: retry.cause.status,
        failure: diagnostics::failure_name(retry.cause.failure).to_owned(),
    }
}
