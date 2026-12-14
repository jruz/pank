use serde_json::Value;
use std::collections;

pub struct Snapshot {
    pub arguments: Value,
    pub output: String,
    pub settlement: Value,
    pub tools: std::sync::Arc<History>,
}

#[derive(Clone)]
pub struct Entry {
    pub arguments: String,
    pub elapsed: Option<std::time::Duration>,
    pub label: String,
    pub live: bool,
    pub output: Option<String>,
    pub started: Option<std::time::Instant>,
}

#[derive(Clone, Default)]
pub struct History {
    pub entries: Vec<Entry>,
    pub jobs: collections::BTreeMap<String, String>,
    pub running: usize,
}

pub fn start(history: &mut History, label: String, arguments: String) {
    let now = std::time::Instant::now();
    let entry = Entry {
        elapsed: None,
        started: Some(now),
        live: true,
        arguments,
        label,
        output: None,
    };
    history.running += 1;
    history.entries.push(entry);
}

pub fn notice(history: &mut History, detail: String) {
    let empty = String::new();
    let entry = Entry {
        elapsed: None,
        started: None,
        live: true,
        arguments: String::new(),
        label: detail,
        output: Some(empty),
    };
    history.entries.push(entry);
}

fn active(history: &mut History) -> Option<&mut Entry> {
    history
        .entries
        .iter_mut()
        .rev()
        .find(|entry| entry.live && entry.output.is_none())
}

pub fn label(history: &mut History, value: String) {
    if let Some(entry) = active(history)
        && !value.contains('\n')
    {
        entry.label = value;
    }
}

pub fn finish(history: &mut History, value: String) {
    if let Some(entry) = active(history) {
        entry.elapsed = entry.started.map(|time| time.elapsed());
        entry.output = Some(value);
        history.running -= 1;
    }
}

pub fn replay(history: &mut History, items: &[Value]) {
    let mut results = collections::HashMap::new();
    for item in items {
        if let (Some(id), Some(output)) = (
            item.get("call_id").and_then(Value::as_str),
            item.get("output").and_then(Value::as_str),
        ) {
            results.insert(id, output);
        }
    }
    for item in items {
        if item.get("type").and_then(Value::as_str) != Some("function_call") {
            continue;
        }
        if let (Some(id), Some(name), Some(arguments)) = (
            item.get("call_id").and_then(Value::as_str),
            item.get("name").and_then(Value::as_str),
            item.get("arguments").and_then(Value::as_str),
        ) {
            let entry = Entry {
                elapsed: None,
                started: None,
                live: false,
                arguments: arguments.to_owned(),
                label: name.to_owned(),
                output: results.get(id).map(|value| (*value).to_owned()),
            };
            history.entries.push(entry);
        }
    }
}
