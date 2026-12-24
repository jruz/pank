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
    pub failed: bool,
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
        failed: false,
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
        failed: false,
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

pub fn fail(history: &mut History, value: String) {
    if let Some(entry) = active(history) {
        entry.failed = true;
    }
    finish(history, value);
}

pub fn finish(history: &mut History, value: String) {
    if let Some(entry) = active(history) {
        entry.elapsed = entry.started.map(|time| time.elapsed());
        entry.output = Some(value);
        history.running -= 1;
    }
}

#[must_use]
pub fn view(saved: &crate::context::Conversation) -> Vec<Value> {
    let mut items = Vec::new();
    for (index, item) in saved.history.iter().enumerate() {
        if item.get("call_id").is_none() && !saved.journal.records.contains_key(&index) {
            continue;
        }
        if let Some(record) = saved.journal.records.get(&index) {
            let entry = if record.get("type").and_then(Value::as_str) == Some("tool_call") {
                let arguments = record.get("arguments").map(Value::to_string);
                serde_json::json!({"type":"function_call","name":record.get("name"),"arguments":arguments,"call_id":record.get("callId")})
            } else {
                serde_json::json!({"call_id":record.get("callId"),"output":record.get("content"),"details":record.get("details"),"status":record.get("status"),"elapsed":record.get("durationMs")})
            };
            items.push(entry);
        } else {
            let legacy = item.clone();
            items.push(legacy);
        }
    }
    items
}

pub fn replay(history: &mut History, items: &[Value]) {
    let mut results = collections::HashMap::new();
    for item in items {
        if let (Some(id), Some(output)) = (
            item.get("call_id").and_then(Value::as_str),
            item.get("output").and_then(Value::as_str),
        ) {
            let elapsed = item
                .get("elapsed")
                .and_then(Value::as_u64)
                .map(std::time::Duration::from_millis);
            let status = item.get("status").and_then(Value::as_str);
            let detail = item.get("details").and_then(Value::as_str);
            results.insert(id, (output, elapsed, status, detail));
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
            let result = results.get(id);
            let label = match result.and_then(|data| data.2) {
                Some(status) if status != "success" => format!("{name} [{status}]"),
                _ => name.to_owned(),
            };
            let entry = Entry {
                elapsed: result.and_then(|data| data.1),
                started: None,
                live: false,
                failed: result
                    .and_then(|data| data.2)
                    .is_some_and(|status| status != "success"),
                arguments: arguments.to_owned(),
                label,
                output: result.map(|value| match value.3 {
                    Some(detail) => detail.to_owned(),
                    None => value.0.to_owned(),
                }),
            };
            history.entries.push(entry);
        }
    }
}
