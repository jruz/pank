use crate::{
    digest,
    provider::{self, Provider},
};
use serde::Deserialize as _;
use serde_json::Value;
use std::{borrow::Cow, collections::BTreeMap};

pub type Change = pank_gleam::contracts::context::Change;
pub type Occupancy = pank_gleam::contracts::context::Occupancy;
use pank_gleam::contracts::context::{Counts, Report};

pub type Files = BTreeMap<String, String>;

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Usage {
    #[serde(skip_serializing_if = "Option::is_none")]
    context: Option<Occupancy>,
    #[serde(flatten)]
    turn: Turn,
}

#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
pub struct Turn {
    #[serde(skip_serializing_if = "Option::is_none")]
    input_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_tokens_details: Option<Details>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_tokens: Option<u64>,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
struct Details {
    cache_write_tokens: Option<u32>,
    cached_tokens: Option<u32>,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct History {
    digest: String,
    length: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fingerprint {
    cache_key: Option<String>,
    files: Files,
    history: History,
    instructions: String,
    settings: String,
    tools: String,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(tag = "type", rename = "request", rename_all = "camelCase")]
pub struct Record {
    pub changed: Option<Vec<Change>>,
    pub fast: Option<bool>,
    pub fingerprint: Option<Fingerprint>,
    pub model: String,
    pub provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub received: Option<u64>,
    pub sent: Option<u64>,
    pub thinking_level: String,
    pub usage: Option<Value>,
}

pub struct Prompt<'prompt> {
    pub body: &'prompt Value,
    pub cache_key: Option<&'prompt str>,
    pub files: &'prompt Files,
    pub history: &'prompt [Cow<'prompt, Value>],
    pub instructions: &'prompt str,
    pub sent: u64,
    pub tools: &'prompt Value,
}

fn prefixes(items: &[Cow<'_, Value>]) -> Vec<String> {
    items
        .iter()
        .scan(digest::SEED, |hash, item| {
            let line = format!("{item}\n");
            *hash = digest::extend(*hash, &line);
            let prefix = digest::hex(*hash);
            Some(prefix)
        })
        .collect()
}

#[must_use]
pub fn prompt_hash(record: &Record) -> Option<String> {
    record
        .fingerprint
        .as_ref()
        .map(|value| value.instructions.clone())
}

fn settings(body: &Value) -> String {
    let fields = body
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, value)| !value.is_array())
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    let text = Value::Object(fields).to_string();
    digest::text(&text)
}

fn fingerprint(prompt: &Prompt<'_>, prefixes: &[String]) -> Fingerprint {
    let whole = match prefixes.last() {
        Some(prefix) => prefix.clone(),
        None => digest::text(""),
    };
    let definitions = prompt.tools.to_string();
    Fingerprint {
        cache_key: prompt.cache_key.map(digest::text),
        files: prompt.files.clone(),
        history: History {
            digest: whole,
            length: prefixes.len(),
        },
        instructions: digest::text(prompt.instructions),
        settings: settings(prompt.body),
        tools: digest::text(&definitions),
    }
}

fn extends(previous: &History, prefixes: &[String]) -> bool {
    let Some(last) = previous.length.checked_sub(1) else {
        return true;
    };
    prefixes.get(last) == Some(&previous.digest)
}

fn changed_files(previous: &Files, current: &Files) -> Vec<String> {
    let removed = previous.keys().filter(|path| !current.contains_key(*path));
    current
        .iter()
        .filter(|(path, digest)| previous.get(*path) != Some(*digest))
        .map(|(path, _)| path)
        .chain(removed)
        .cloned()
        .collect()
}

fn selection(previous: &Record, provider: &Provider) -> Vec<Change> {
    let level = provider::thinking_text(&provider.effort);
    let mut changes = Vec::new();
    if previous.provider != provider.name {
        changes.push(Change::Provider {
            from: previous.provider.clone(),
            to: provider.name.clone(),
        });
    }
    if previous.model != provider.model {
        changes.push(Change::Model {
            from: previous.model.clone(),
            to: provider.model.clone(),
        });
    }
    if previous.thinking_level != level {
        changes.push(Change::Reasoning {
            from: previous.thinking_level.clone(),
            to: level.to_owned(),
        });
    }
    changes
}

fn compare(
    previous: &Record,
    provider: &Provider,
    current: &Fingerprint,
    prefixes: &[String],
) -> Option<Vec<Change>> {
    let known = previous.fingerprint.as_ref()?;
    let mut changes = selection(previous, provider);
    if known.cache_key != current.cache_key {
        changes.push(Change::CacheKey);
    }
    let instructed = known.instructions != current.instructions;
    if changes.is_empty() && !instructed && known.settings != current.settings {
        changes.push(Change::Settings);
    }
    if known.tools != current.tools {
        changes.push(Change::Tools);
    }
    if instructed {
        let files = changed_files(&known.files, &current.files);
        changes.push(Change::Instructions { files });
    }
    if !extends(&known.history, prefixes) {
        changes.push(Change::History);
    }
    Some(changes)
}

#[must_use]
pub fn record(previous: Option<&Record>, provider: &Provider, prompt: &Prompt<'_>) -> Record {
    let prefixes = prefixes(prompt.history);
    let current = fingerprint(prompt, &prefixes);
    let changed = previous.and_then(|known| compare(known, provider, &current, &prefixes));
    let fast = provider::fast(provider);
    Record {
        changed,
        fast: Some(fast),
        fingerprint: Some(current),
        model: provider.model.clone(),
        provider: provider.name.clone(),
        received: None,
        sent: Some(prompt.sent),
        thinking_level: provider::thinking_text(&provider.effort).to_owned(),
        usage: None,
    }
}

#[must_use]
pub fn usage(record: &Record) -> Option<Usage> {
    let reported = record.usage.as_ref()?;
    match Usage::deserialize(reported) {
        Ok(usage) => Some(usage),
        Err(error) => {
            tracing::warn!(%error, "Invalid optional usage");
            None
        }
    }
}

pub fn acp_usage(
    context: Option<Occupancy>,
    turn: Option<Turn>,
) -> Result<Option<Value>, serde_json::Error> {
    let turn = match turn {
        Some(counts) => counts,
        None if context.is_none() => return Ok(None),
        None => Turn::default(),
    };
    let usage = Usage { context, turn };
    serde_json::to_value(usage).map(Some)
}

#[must_use]
pub const fn input(usage: &Usage) -> Option<u32> {
    usage.turn.input_tokens
}

#[must_use]
pub const fn output(usage: &Usage) -> Option<u64> {
    usage.turn.output_tokens
}

#[must_use]
pub fn cached(usage: &Usage) -> Option<u32> {
    usage.turn.input_tokens_details.as_ref()?.cached_tokens
}

#[must_use]
pub fn written(usage: &Usage) -> Option<u32> {
    usage.turn.input_tokens_details.as_ref()?.cache_write_tokens
}

#[must_use]
pub fn missed(conversation: &[Record]) -> bool {
    let [_first, .., latest] = conversation else {
        return false;
    };
    usage(latest).as_ref().and_then(cached) == Some(0)
}

#[must_use]
pub fn view(records: &[Record], restored: usize) -> Vec<Report> {
    records
        .iter()
        .enumerate()
        .rev()
        .map(|(index, record)| {
            let usage = usage(record).map(|counts| Counts {
                input: input(&counts),
                cached: cached(&counts),
                written: written(&counts),
                output: counts.turn.output_tokens,
                occupancy: counts.context,
            });
            Report {
                number: index + 1,
                usage,
                changed: record.changed.clone(),
                restored: index < restored,
            }
        })
        .collect()
}
