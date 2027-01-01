use crate::delay::Delay;
use crate::operation::{self, Calls, Change, Operation, Operations, Outcome};
use pank_gleam::contracts::chat;
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections,
    sync::Arc,
    time::{Duration, Instant},
};

pub struct Snapshot {
    pub cwd: Option<String>,
    pub id: String,
    pub message: String,
    pub model: String,
    pub output: String,
    pub revision: Option<crate::review::Observation>,
    pub role: String,
    pub session: Option<String>,
    pub settlement: Option<chat::WorkerSettlement>,
    pub state: chat::WorkerState,
    pub tokens: Option<u32>,
    pub tools: Arc<History>,
    pub window: std::num::NonZeroU32,
}

#[derive(Clone)]
enum Entry {
    Notice(String),
    Tool(Arc<Invocation>),
}

#[derive(Clone)]
struct Invocation {
    arguments: Value,
    call: String,
    label: String,
    operations: Operations,
    raw: String,
    state: State,
}

#[derive(Clone)]
enum State {
    Missing,
    Restored {
        elapsed: Option<Duration>,
        result: Completion,
    },
    Running(Instant),
    Settled {
        elapsed: Duration,
        finished: Instant,
        result: Completion,
    },
    Unreported {
        elapsed: Option<Duration>,
        output: String,
    },
}

#[derive(Clone)]
enum Completion {
    Edited(String, Vec<chat::EditLine>),
    Error(String),
    Success(String),
}

#[derive(Clone)]
pub struct Call {
    agent: Option<String>,
    entry: Arc<Invocation>,
    operations: Operations,
}

pub enum Card<'history> {
    Notice(&'history str),
    Tool(Call),
}

#[derive(Deserialize)]
struct LaunchItemArgs {
    arguments: Option<Value>,
    command: Option<String>,
    tool: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum PhaseArgument {
    Identifier(String),
    Whole(std::num::NonZeroU32),
}

#[derive(Deserialize)]
struct CallArgs {
    action: Option<String>,
    command: Option<String>,
    commands: Option<Vec<LaunchItemArgs>>,
    cwd: Option<String>,
    edits: Option<Value>,
    id: Option<String>,
    message: Option<String>,
    patch: Option<String>,
    path: Option<String>,
    phase: Option<PhaseArgument>,
    query: Option<String>,
    role: Option<String>,
    source: Option<String>,
}

#[derive(Deserialize)]
struct ShellJson {
    status: Option<Value>,
    #[serde(default)]
    stderr: String,
    #[serde(default)]
    stdout: String,
}

enum Activity {
    Finished(Instant),
    Restored,
    Running,
}

pub struct Shown {
    pub call: Call,
    pub until: Option<Instant>,
}

pub struct Worker {
    pub agent: String,
    pub delay: Option<Delay>,
    pub history: Arc<History>,
}

#[derive(Clone, Default)]
pub struct History {
    entries: Vec<Entry>,
    jobs: Arc<Calls>,
}

#[must_use]
pub fn worker_json(worker: &Snapshot) -> Value {
    let state = match worker.state {
        chat::WorkerState::Running => "running",
        chat::WorkerState::Settling => "settling",
        chat::WorkerState::Ready => "ready",
        chat::WorkerState::Failed => "failed",
        chat::WorkerState::SaveFailed => "save_failed",
        chat::WorkerState::Closed => "closed",
    };
    serde_json::json!({
        "id": worker.id,
        "session": worker.session,
        "cwd": worker.cwd,
        "role": worker.role,
        "model": worker.model,
        "tokens": worker.tokens,
        "window": worker.window,
        "state": state,
        "revision": worker.revision,
        "message": worker.message
    })
}

pub fn refresh(history: &mut History, jobs: Arc<Calls>) {
    history.jobs = jobs;
}

pub fn refresh_worker(history: &mut Arc<History>, jobs: Arc<Calls>) {
    if !Arc::ptr_eq(&history.jobs, &jobs) {
        Arc::make_mut(history).jobs = jobs;
    }
}

#[must_use]
pub fn elapsed(call: &Call) -> Option<Duration> {
    match call.entry.state {
        State::Running(started) => {
            let duration = started.elapsed();
            Some(duration)
        }
        State::Settled { elapsed, .. } => Some(elapsed),
        State::Restored { elapsed, .. } | State::Unreported { elapsed, .. } => elapsed,
        State::Missing => None,
    }
}

#[must_use]
pub fn label_text(call: &Call) -> &str {
    &call.entry.label
}

#[must_use]
pub fn output(call: &Call) -> Option<&str> {
    let completion = match &call.entry.state {
        State::Settled { result, .. } | State::Restored { result, .. } => result,
        State::Unreported { output, .. } => return Some(output),
        State::Missing | State::Running(_) => return None,
    };
    match completion {
        Completion::Edited(text, _) | Completion::Success(text) | Completion::Error(text) => {
            Some(text)
        }
    }
}

fn visible_arguments(name: &str, raw: &str) -> Option<Value> {
    let arguments = parse_arguments(raw);
    if name == "ui_control" && arguments.get("action").and_then(Value::as_str) == Some("snapshot") {
        return None;
    }
    Some(arguments)
}

fn parse_arguments(raw: &str) -> Value {
    match serde_json::from_str::<Value>(raw) {
        Ok(value @ Value::Object(_)) => value,
        Ok(_) | Err(_) => serde_json::json!({"invalid":raw}),
    }
}

#[must_use]
pub fn snippet(text: &str) -> chat::Snippet {
    if let Some((first, _)) = text.split_once('\n') {
        chat::Snippet::MultiLine {
            first: first.to_owned(),
            full: text.to_owned(),
        }
    } else {
        let line = text.to_owned();
        chat::Snippet::SingleLine(line)
    }
}

fn delegation_kind(label: &str) -> Option<chat::DelegationKind> {
    let head = label.split([' ', ':']).next()?;
    match head {
        "subagents_spawn" => Some(chat::DelegationKind::Spawn),
        "subagents_list" => Some(chat::DelegationKind::List),
        "subagents_steer" => Some(chat::DelegationKind::Steer),
        "subagents_terminate" => Some(chat::DelegationKind::Terminate),
        _ => None,
    }
}

fn parse_shell(label: &str, result: Option<&str>) -> Option<chat::ShellOutput> {
    if label != "bash" {
        return None;
    }
    let raw = result?;
    let parsed: ShellJson = match serde_json::from_str(raw) {
        Ok(value) => value,
        Err(error) => {
            tracing::debug!(%error);
            return None;
        }
    };
    let status = parsed.status.and_then(|value| match value {
        Value::Null => None,
        Value::String(text) => Some(text),
        other @ (Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_)) => {
            let text = other.to_string();
            Some(text)
        }
    });
    Some(chat::ShellOutput {
        status,
        stdout: parsed.stdout,
        stderr: parsed.stderr,
    })
}

fn launch_command(item: LaunchItemArgs) -> Option<chat::LaunchCommand> {
    match (item.tool, item.command) {
        (Some(tool), None) => {
            let args = item.arguments?;
            let query = if let Some(text) = args.get("query").and_then(Value::as_str) {
                snippet(text)
            } else {
                let json = args.to_string();
                snippet(&json)
            };
            Some(chat::LaunchCommand::Tool { tool, query })
        }
        (None, Some(command)) => {
            let cmd = snippet(&command);
            let bash = chat::LaunchCommand::Bash(cmd);
            Some(bash)
        }
        _ => None,
    }
}

fn script_call(parent: &Value, index: usize, op: &Operation) -> Option<chat::ScriptCall> {
    let operation = operation::live(op);
    if let Some(call) = operation::invocation(op) {
        let args = parse_arguments(&call.arguments);
        let command = args.get("command").and_then(Value::as_str).map(snippet);
        return Some(chat::ScriptCall {
            name: call.name.clone(),
            arguments: snippet(&call.arguments),
            command,
            operation,
        });
    }
    let input = parent.get("paths")?.get(index)?;
    let arguments = if let Some(path) = input.as_str() {
        snippet(path)
    } else {
        let json = input.to_string();
        snippet(&json)
    };
    Some(chat::ScriptCall {
        name: "read".to_owned(),
        arguments,
        command: None,
        operation,
    })
}

#[must_use]
pub fn call_detail(call: &Call) -> chat::CallDetail {
    if let State::Settled {
        result: Completion::Edited(output, lines),
        ..
    } = &call.entry.state
    {
        let path = call.entry.arguments.get("path").and_then(Value::as_str);
        let summary = match path {
            Some(path) => snippet(path),
            None => snippet(output),
        };
        return chat::CallDetail::Edits {
            summary,
            lines: lines.clone(),
        };
    }
    let raw = snippet(&call.entry.raw);
    let value = call.entry.arguments.clone();
    let args: CallArgs = match serde_json::from_value(value) {
        Ok(parsed) => parsed,
        Err(error) => {
            tracing::debug!(%error);
            return chat::CallDetail::Generic(raw);
        }
    };
    if let Some(kind) = delegation_kind(&call.entry.label) {
        return chat::CallDetail::Delegation {
            kind,
            role: args.role,
            phase: args.phase.map(|argument| match argument {
                PhaseArgument::Identifier(label) => label,
                PhaseArgument::Whole(number) => number.to_string(),
            }),
            cwd: args.cwd,
            id: args.id,
            message: args.message.as_deref().map(snippet),
            raw,
        };
    }
    if let Some(commands) = args.commands {
        let Some(items) = commands.into_iter().map(launch_command).collect() else {
            return chat::CallDetail::Generic(raw);
        };
        return chat::CallDetail::Launch(items);
    }
    if let Some(command) = args.command {
        let result = output(call);
        let shell = parse_shell(&call.entry.label, result);
        return chat::CallDetail::BashCommand {
            command: snippet(&command),
            shell,
        };
    }
    if args.source.is_some() || call.entry.label == "codemode" {
        let source = args.source.as_deref().map_or(raw, snippet);
        let calls = call
            .operations
            .iter()
            .filter_map(|(&index, op)| script_call(&call.entry.arguments, index, op))
            .collect();
        return chat::CallDetail::Script { source, calls };
    }
    if args.patch.is_some() {
        let summary = snippet("patch");
        return chat::CallDetail::Generic(summary);
    }
    let summary = args
        .action
        .or(args.path)
        .or(args.query)
        .map_or(raw, |text| snippet(&text));
    if args.edits.is_some() {
        return chat::CallDetail::Edits {
            summary,
            lines: Vec::new(),
        };
    }
    chat::CallDetail::Generic(summary)
}

#[must_use]
pub fn live_call(call: &Call) -> Option<chat::LiveCall> {
    let chat::CallStatus::Live { state, operations } = call_status(call) else {
        return None;
    };
    Some(chat::LiveCall {
        agent: call.agent.clone(),
        label: call.entry.label.clone(),
        detail: call_detail(call),
        state,
        operations,
    })
}

#[must_use]
pub fn call_status(call: &Call) -> chat::CallStatus {
    match &call.entry.state {
        State::Running(started) => {
            let elapsed = started.elapsed();
            let ms = operation::elapsed_ms(elapsed);
            chat::CallStatus::Live {
                state: chat::LiveCallState::Running(ms),
                operations: call
                    .operations
                    .iter()
                    .map(|(&index, op)| (index, operation::live(op)))
                    .collect(),
            }
        }
        State::Settled {
            elapsed, result, ..
        } => {
            let state = match result {
                Completion::Edited(text, _) | Completion::Success(text) => {
                    chat::LiveCallState::Succeeded {
                        elapsed_ms: operation::elapsed_ms(*elapsed),
                        output: snippet(text),
                    }
                }
                Completion::Error(text) => chat::LiveCallState::Failed {
                    elapsed_ms: operation::elapsed_ms(*elapsed),
                    output: snippet(text),
                },
            };
            chat::CallStatus::Live {
                state,
                operations: call
                    .operations
                    .iter()
                    .map(|(&index, op)| (index, operation::live(op)))
                    .collect(),
            }
        }
        State::Missing => chat::CallStatus::Restored {
            state: chat::RestoredCallState::Missing,
            operations: call
                .operations
                .iter()
                .filter_map(|(&index, op)| Some((index, operation::restored(op)?)))
                .collect(),
        },
        State::Unreported { elapsed, output } => chat::CallStatus::Restored {
            state: chat::RestoredCallState::Unreported {
                elapsed_ms: elapsed.map(operation::elapsed_ms),
                output: snippet(output),
            },
            operations: call
                .operations
                .iter()
                .filter_map(|(&index, op)| Some((index, operation::restored(op)?)))
                .collect(),
        },
        State::Restored { elapsed, result } => {
            let state = match result {
                Completion::Edited(text, _) | Completion::Success(text) => {
                    chat::RestoredCallState::Succeeded {
                        elapsed_ms: elapsed.map(operation::elapsed_ms),
                        output: snippet(text),
                    }
                }
                Completion::Error(text) => chat::RestoredCallState::Failed {
                    elapsed_ms: elapsed.map(operation::elapsed_ms),
                    output: snippet(text),
                },
            };
            chat::CallStatus::Restored {
                state,
                operations: call
                    .operations
                    .iter()
                    .filter_map(|(&index, op)| Some((index, operation::restored(op)?)))
                    .collect(),
            }
        }
    }
}

fn push(history: &mut History, invocation: Invocation) {
    let shared = Arc::new(invocation);
    let entry = Entry::Tool(shared);
    history.entries.push(entry);
}

pub fn start(history: &mut History, call: String, label: String, arguments: String) {
    if call.is_empty() || shows(history, &call) {
        return;
    }
    let Some(parsed) = visible_arguments(&label, &arguments) else {
        return;
    };
    let now = Instant::now();
    let invocation = Invocation {
        arguments: parsed,
        raw: arguments,
        call,
        label,
        operations: Operations::new(),
        state: State::Running(now),
    };
    push(history, invocation);
}

pub fn notice(history: &mut History, detail: String) {
    let notice = Entry::Notice(detail);
    history.entries.push(notice);
}

fn pending(entry: &Invocation) -> bool {
    matches!(entry.state, State::Running(_))
}

#[must_use]
pub fn running(history: &History) -> usize {
    history
        .entries
        .iter()
        .filter(|item| matches!(item, Entry::Tool(entry) if pending(entry)))
        .count()
}

fn active<'history>(
    history: &'history mut History,
    call: &str,
) -> Option<&'history mut Invocation> {
    history
        .entries
        .iter_mut()
        .rev()
        .find_map(|item| match item {
            Entry::Tool(entry) if pending(entry) && entry.call == call => Some(entry),
            Entry::Notice(_) | Entry::Tool(_) => None,
        })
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
        let operation = change.operation.clone();
        entry.operations.insert(change.index, operation);
    }
}

fn settle(entry: &mut Invocation, result: Completion) {
    if let State::Running(started) = entry.state {
        let finished = Instant::now();
        entry.state = State::Settled {
            elapsed: finished - started,
            finished,
            result,
        };
    }
}

pub fn fail(history: &mut History, call: &str, value: String) {
    if let Some(entry) = active(history, call) {
        let result = Completion::Error(value);
        settle(entry, result);
    }
}

pub fn edited(history: &mut History, call: &str, output: String, lines: Vec<chat::EditLine>) {
    if let Some(entry) = active(history, call) {
        let result = Completion::Edited(output, lines);
        settle(entry, result);
    }
}

pub fn finish(history: &mut History, call: &str, value: String) {
    if let Some(entry) = active(history, call) {
        let result = Completion::Success(value);
        settle(entry, result);
    }
}

pub fn cancel(history: &mut History, reason: &str) {
    for item in &mut history.entries {
        let Entry::Tool(shared) = item else { continue };
        if !pending(shared) {
            continue;
        }
        let entry = Arc::make_mut(shared);
        for operation in entry.operations.values_mut() {
            let previous = operation.clone();
            *operation = operation::settle(previous, Outcome::Error);
        }
        let output = reason.to_owned();
        let result = Completion::Error(output);
        settle(entry, result);
    }
}

#[must_use]
pub fn shows(history: &History, call: &str) -> bool {
    history
        .entries
        .iter()
        .rev()
        .any(|item| matches!(item, Entry::Tool(entry) if entry.call == call))
}

fn snapshot(history: &History, entry: &Arc<Invocation>, agent: Option<&str>) -> Call {
    let mut operations = entry.operations.clone();
    if let Some(jobs) = history.jobs.get(&entry.call) {
        let current = jobs.iter().map(|(&index, op)| (index, op.clone()));
        operations.extend(current);
    }
    Call {
        agent: agent.map(str::to_owned),
        entry: Arc::clone(entry),
        operations,
    }
}

pub fn recent(history: &History) -> impl ExactSizeIterator<Item = usize> {
    (0..history.entries.len()).rev()
}

#[must_use]
pub fn card(history: &History, index: usize) -> Option<Card<'_>> {
    let card = match history.entries.get(index)? {
        Entry::Notice(text) => Card::Notice(text),
        Entry::Tool(entry) => {
            let call = snapshot(history, entry, None);
            Card::Tool(call)
        }
    };
    Some(card)
}

#[must_use]
pub fn operations(call: &Call) -> &Operations {
    &call.operations
}

pub fn current(history: &History, agent: Option<&str>) -> impl Iterator<Item = Call> {
    history.entries.iter().rev().filter_map(move |item| {
        let Entry::Tool(entry) = item else {
            return None;
        };
        let live = matches!(entry.state, State::Running(_) | State::Settled { .. });
        (live || history.jobs.contains_key(&entry.call)).then(|| snapshot(history, entry, agent))
    })
}

#[must_use]
pub fn order(call: &Call) -> Option<Instant> {
    match call.entry.state {
        State::Running(started) => Some(started),
        State::Settled {
            finished, elapsed, ..
        } => finished.checked_sub(elapsed),
        State::Restored { .. } | State::Unreported { .. } | State::Missing => None,
    }
}

fn activity(call: &Call) -> Activity {
    if pending(&call.entry)
        || call
            .operations
            .values()
            .any(|item| matches!(item, Operation::Running(..)))
    {
        return Activity::Running;
    }
    let operations = call.operations.values().filter_map(operation::finished);
    let returned = match call.entry.state {
        State::Settled { finished, .. } => Some(finished),
        State::Running(_) | State::Missing | State::Restored { .. } | State::Unreported { .. } => {
            None
        }
    };
    operations
        .chain(returned)
        .max()
        .map_or(Activity::Restored, Activity::Finished)
}

#[must_use]
pub fn shown(newest_first: Vec<Call>, linger: Duration, now: Instant) -> Option<Shown> {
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

pub fn restore(history: &mut History, calls: &Calls) {
    for item in &mut history.entries {
        if let Entry::Tool(entry) = item
            && matches!(
                entry.state,
                State::Restored { .. } | State::Unreported { .. } | State::Missing
            )
            && let Some(operations) = calls.get(&entry.call)
        {
            Arc::make_mut(entry).operations = operations
                .iter()
                .filter(|(_, op)| matches!(op, Operation::Settled { .. }))
                .map(|(&index, op)| (index, op.clone()))
                .collect();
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

fn restored(item: &Value) -> Option<State> {
    let output = item
        .get("details")
        .and_then(Value::as_str)
        .or_else(|| item.get("output")?.as_str())?
        .to_owned();
    let elapsed = item
        .get("elapsed")
        .and_then(Value::as_u64)
        .map(Duration::from_millis);
    let result = match item.get("status").and_then(Value::as_str) {
        Some("success") => Completion::Success(output),
        Some(_) => Completion::Error(output),
        None => return Some(State::Unreported { elapsed, output }),
    };
    Some(State::Restored { elapsed, result })
}

pub fn replay(history: &mut History, items: &[Value]) {
    let mut results = collections::HashMap::new();
    let mut seen = collections::HashSet::new();
    for item in items {
        if let Some(id) = item.get("call_id").and_then(Value::as_str)
            && item.get("output").is_some()
        {
            results.entry(id).or_insert(item);
        }
    }
    for item in items {
        if item.get("type").and_then(Value::as_str) != Some("function_call") {
            continue;
        }
        let (Some(id), Some(name), Some(arguments)) = (
            item.get("call_id").and_then(Value::as_str),
            item.get("name").and_then(Value::as_str),
            item.get("arguments").and_then(Value::as_str),
        ) else {
            continue;
        };
        if id.is_empty() || !seen.insert(id) {
            continue;
        }
        let Some(parsed) = visible_arguments(name, arguments) else {
            continue;
        };
        let result = results.get(id).copied();
        let label = match result.and_then(|data| data.get("status")?.as_str()) {
            None | Some("error" | "success") => name.to_owned(),
            Some(status) => format!("{name} [{status}]"),
        };
        let state = match result.and_then(restored) {
            Some(state) => state,
            None => State::Missing,
        };
        let invocation = Invocation {
            arguments: parsed,
            raw: arguments.to_owned(),
            call: id.to_owned(),
            label,
            operations: Operations::new(),
            state,
        };
        push(history, invocation);
    }
}
