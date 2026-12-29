use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use std::time::Duration;

const CHECK: Duration = Duration::from_secs(5);
const LONGEST: u32 = 300;
const MARGIN: Duration = Duration::from_secs(3);
const SHORTEST: u32 = 5;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Pause {
    pub provider: String,
    pub until: Timestamp,
}

fn shortest(rejections: u32) -> Duration {
    let doublings = rejections.saturating_sub(1);
    let seconds = 2_u32
        .saturating_pow(doublings)
        .saturating_mul(SHORTEST)
        .min(LONGEST);
    let total = u64::from(seconds);
    Duration::from_secs(total)
}

pub fn schedule(provider: String, resets_at: u64, rejections: u32) -> Result<Pause, jiff::Error> {
    let wait = shortest(rejections);
    let earliest = Timestamp::now().checked_add(wait)?;
    let reset = Duration::from_secs(resets_at);
    let settled = Timestamp::UNIX_EPOCH
        .checked_add(reset)?
        .checked_add(MARGIN)?;
    let until = settled.max(earliest);
    let resumes_at = until.as_second();
    tracing::info!(event = "request_paused", rejections, resumes_at);
    Ok(Pause { provider, until })
}

pub async fn elapsed(until: Timestamp) {
    loop {
        let now = Timestamp::now();
        if now >= until {
            return;
        }
        let remaining = now.duration_until(until).unsigned_abs();
        let delay = remaining.min(CHECK);
        tokio::time::sleep(delay).await;
    }
}

fn moment(local: &ZonedDateTime) -> serde_json::Value {
    serde_json::json!({
        "date": local.strftime("%Y-%m-%d").to_string(),
        "day": local.strftime("%-d").to_string(),
        "month": local.strftime("%B").to_string(),
        "time": local.strftime("%H:%M").to_string(),
        "weekday": local.strftime("%A").to_string()
    })
}

#[must_use]
pub fn fact(agent: Option<&str>, pause: &Pause) -> serde_json::Value {
    let zone = TimeZone::system();
    let resume_zone = zone.clone();
    let until = pause.until.to_zoned_datetime(resume_zone);
    let now = Timestamp::now().to_zoned_datetime(zone);
    let current = moment(&now);
    let resume = moment(&until);
    serde_json::json!({
        "agent": agent,
        "now": current,
        "provider": pause.provider,
        "until": resume
    })
}

fn typed_moment(local: &ZonedDateTime) -> pank_gleam::contracts::chat::Moment {
    pank_gleam::contracts::chat::Moment {
        date: local.strftime("%Y-%m-%d").to_string(),
        day: local.strftime("%-d").to_string(),
        month: local.strftime("%B").to_string(),
        time: local.strftime("%H:%M").to_string(),
        weekday: local.strftime("%A").to_string(),
    }
}

#[must_use]
pub fn entry(agent: Option<&str>, pause: &Pause) -> pank_gleam::contracts::chat::Pause {
    let zone = TimeZone::system();
    let resume_zone = zone.clone();
    let until = pause.until.to_zoned_datetime(resume_zone);
    let now = Timestamp::now().to_zoned_datetime(zone);
    pank_gleam::contracts::chat::Pause {
        agent: agent.map(str::to_owned),
        provider: pause.provider.clone(),
        now: typed_moment(&now),
        until: typed_moment(&until),
    }
}
