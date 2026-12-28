use crate::delay::Delay;
use crate::operation::{self, Calls, Change, Operation, Operations, Outcome};
use serde_json::Value;
use std::{collections, sync::Arc};

pub struct Snapshot {
    pub arguments: Value,
    pub output: String,
    pub settlement: Value,
    pub tools: Arc<History>,
}

#[derive(Clone)]
pub struct Entry {
    pub arguments: String,
    pub call: String,
    pub elapsed: Option<std::time::Duration>,
    pub failed: bool,
    pub label: String,
    pub live: bool,
    pub operations: Operations,
    pub output: Option<String>,
    pub started: Option<std::time::Instant>,
}

#[derive(Clone)]
pub struct Call {
    pub agent: Option<String>,
    pub entry: Arc<Entry>,
    pub operations: Operations,
}

enum Activity {
    Finished(std::time::Instant),
    Restored,
    Running,
}

pub struct Shown {
    pub call: Call,
    pub until: Option<std::time::Instant>,
}

pub struct Worker {
    pub agent: String,
    pub delay: Option<Delay>,
    pub history: Arc<History>,
}

#[derive(Clone, Default)]
pub struct History {
    pub entries: Vec<Arc<Entry>>,
    pub jobs: Arc<Calls>,
    pub running: usize,
}

pub fn start(history: &mut History, call: String, label: String, arguments: String) {
    let now = std::time::Instant::now();
    let entry = Entry {
        elapsed: None,
        failed: false,
        started: Some(now),
        live: true,
        arguments,
        call,
        label,
        operations: Operations::new(),
        output: None,
    };
    history.running += 1;
    push(history, entry);
}

pub fn notice(history: &mut History, detail: String) {
    let empty = String::new();
    let entry = Entry {
        elapsed: None,
        failed: false,
        started: None,
        live: true,
        arguments: String::new(),
        call: String::new(),
        label: detail,
        operations: Operations::new(),
        output: Some(empty),
    };
    push(history, entry);
}

fn push(history: &mut History, entry: Entry) {
    let shared = Arc::new(entry);
    history.entries.push(shared);
}

fn pending(entry: &Entry) -> bool {
    entry.live && entry.output.is_none()
}

fn active<'history>(history: &'history mut History, call: &str) -> Option<&'history mut Entry> {
    history
        .entries
        .iter_mut()
        .rev()
        .find(|entry| pending(entry) && entry.call == call)
        .map(Arc::make_mut)
}

pub fn label(history: &mut History, call: &str, value: String) {
    if let Some(entry) = active(history, call)
        && !value.contains('\n')
    {
        entry.label = value;
    }
}

pub fn progress(history: &mut History, change: &Change) {
    if let Some(entry) = active(history, &change.call) {
        entry.operations.insert(change.index, change.operation);
    }
}

fn settle(entry: &mut Entry, value: String) {
    entry.elapsed = entry.started.map(|time| time.elapsed());
    entry.output = Some(value);
}

pub fn fail(history: &mut History, call: &str, value: String) {
    if let Some(entry) = active(history, call) {
        entry.failed = true;
        settle(entry, value);
        history.running -= 1;
    }
}

pub fn finish(history: &mut History, call: &str, value: String) {
    if let Some(entry) = active(history, call) {
        settle(entry, value);
        history.running -= 1;
    }
}

pub fn cancel(history: &mut History, reason: &str) {
    for shared in history.entries.iter_mut().filter(|entry| pending(entry)) {
        let entry = Arc::make_mut(shared);
        entry.failed = true;
        for operation in entry.operations.values_mut() {
            *operation = operation::settle(*operation, Outcome::Error);
        }
        let output = reason.to_owned();
        settle(entry, output);
    }
    history.running = 0;
}

#[must_use]
pub fn shows(history: &History, call: &str) -> bool {
    history.entries.iter().rev().any(|entry| entry.call == call)
}

#[must_use]
pub fn is_notice(entry: &Entry) -> bool {
    entry.arguments.is_empty()
}

pub fn current(history: &History, agent: Option<&str>) -> impl Iterator<Item = Call> {
    history
        .entries
        .iter()
        .rev()
        .filter(|entry| entry.started.is_some() || history.jobs.contains_key(&entry.call))
        .map(move |entry| Call {
            agent: agent.map(str::to_owned),
            entry: Arc::clone(entry),
            operations: operations(history, entry),
        })
}

fn activity(call: &Call) -> Activity {
    let mut operations = call.operations.values().copied();
    if pending(&call.entry) || operations.any(|item| matches!(item, Operation::Running(_))) {
        return Activity::Running;
    }
    let Some((started, elapsed)) = call.entry.started.zip(call.entry.elapsed) else {
        return Activity::Restored;
    };
    let returned = started + elapsed;
    let settled = call.operations.values().copied();
    let finished = settled
        .filter_map(operation::finished)
        .fold(returned, Ord::max);
    Activity::Finished(finished)
}

#[must_use]
pub fn shown(
    newest_first: Vec<Call>,
    linger: std::time::Duration,
    now: std::time::Instant,
) -> Option<Shown> {
    let mut hidden = None;
    for call in newest_first {
        let finished = match activity(&call) {
            Activity::Running => return Some(Shown { call, until: None }),
            Activity::Finished(finished) if hidden.is_none_or(|time| finished > time) => finished,
            Activity::Finished(_) | Activity::Restored => continue,
        };
        let until = Some(finished + linger);
        if until > Some(now) {
            return Some(Shown { call, until });
        }
        hidden = until;
    }
    None
}

#[must_use]
pub fn operations(history: &History, entry: &Entry) -> Operations {
    let launched = history.jobs.get(&entry.call).into_iter().flatten();
    let current = launched.map(|(index, operation)| (*index, *operation));
    let mut merged = entry.operations.clone();
    merged.extend(current);
    merged
}

pub fn restore(history: &mut History, calls: &Calls) {
    for shared in &mut history.entries {
        if let Some(operations) = calls.get(&shared.call) {
            Arc::make_mut(shared).operations.clone_from(operations);
        }
    }
}

#[must_use]
pub fn entry(saved: &crate::context::Conversation, index: usize, item: &Value) -> Option<Value> {
    let Some(record) = saved.journal.records.get(&index) else {
        return item.get("call_id").is_some().then(|| item.clone());
    };
    if record.get("type").and_then(Value::as_str) == Some("tool_call") {
        let arguments = record.get("arguments").map(Value::to_string);
        return Some(
            serde_json::json!({"type":"function_call","name":record.get("name"),"arguments":arguments,"call_id":record.get("callId")}),
        );
    }
    let content = record.get("content");
    let output = match content {
        Some(Value::Array(_)) => record.get("details"),
        _ => content,
    };
    Some(
        serde_json::json!({"call_id":record.get("callId"),"output":output,"details":record.get("details"),"status":record.get("status"),"elapsed":record.get("durationMs")}),
    )
}

#[must_use]
pub fn view(saved: &crate::context::Conversation) -> Vec<Value> {
    saved
        .history
        .iter()
        .enumerate()
        .filter_map(|(index, item)| entry(saved, index, item))
        .collect()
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
                None | Some("error" | "success") => name.to_owned(),
                Some(status) => format!("{name} [{status}]"),
            };
            let entry = Entry {
                elapsed: result.and_then(|data| data.1),
                started: None,
                live: false,
                failed: result
                    .and_then(|data| data.2)
                    .is_some_and(|status| status != "success"),
                arguments: arguments.to_owned(),
                call: id.to_owned(),
                label,
                operations: Operations::new(),
                output: result.map(|value| match value.3 {
                    Some(detail) => detail.to_owned(),
                    None => value.0.to_owned(),
                }),
            };
            push(history, entry);
        }
    }
}
