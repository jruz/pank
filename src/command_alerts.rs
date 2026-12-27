use regex::Regex;
use std::time::{Duration, Instant};

pub struct Watch {
    interval: Duration,
    pending: Vec<u8>,
    previous: Option<(Instant, String)>,
}

pub fn pattern<'de, D>(input: D) -> Result<Option<Regex>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw: String = serde::Deserialize::deserialize(input)?;
    let regex = Regex::new(&raw).map_err(serde::de::Error::custom)?;
    let pattern = Some(regex);
    Ok(pattern)
}

pub fn watch(interval: u64) -> Watch {
    Watch {
        pending: Vec::new(),
        interval: Duration::from_millis(interval),
        previous: None,
    }
}

pub fn observe(
    watch: &mut Watch,
    ready: &mut Option<Regex>,
    alert: Option<&Regex>,
    bytes: &[u8],
) -> Vec<(&'static str, String)> {
    let mut messages = Vec::new();
    if ready.is_none() && alert.is_none() {
        return messages;
    }
    for part in bytes.split_inclusive(|byte| *byte == b'\n') {
        watch.pending.extend(part);
        let raw = String::from_utf8_lossy(&watch.pending);
        let line = raw.trim_end_matches(['\r', '\n']);
        if ready.as_ref().is_some_and(|regex| regex.is_match(line)) {
            *ready = None;
            messages.push(("ready", line.chars().take(512).collect()));
        }
        if let Some(regex) = alert
            && watch
                .previous
                .as_ref()
                .is_none_or(|(time, previous)| time.elapsed() >= watch.interval && previous != line)
            && regex.is_match(line)
        {
            watch.previous = Some((Instant::now(), line.to_owned()));
            messages.push(("alert", line.chars().take(512).collect()));
        }
        if watch.pending.len() > 8192 {
            let excess = watch.pending.len() - 4096;
            watch.pending.drain(..excess);
        }
        if part.ends_with(b"\n") {
            watch.pending.clear();
        }
    }
    messages
}
