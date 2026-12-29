use super::Contract;
use crate::{
    Module,
    boundary::{self, text, variant},
    host,
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HookEvent {
    Input,
    Tool(String),
    Stop,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Plan {
    Skip,
    Run {
        directories: Vec<String>,
        program: String,
        arguments: Vec<String>,
        timeout_seconds: u64,
        tool: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HookOutput {
    Empty,
    ToolDecision { block: bool, reason: String },
    StatusWarning(String),
    Plain(String),
    Malformed(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Judgment {
    Allow,
    Deny(String),
    Warn(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    Command(HookEvent),
    Result {
        event: HookEvent,
        output: HookOutput,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reply {
    Command(Plan),
    Result(Judgment),
}

const SOURCE: &str = include_str!("../../../../extensions/src/pank/lifecycle.gleam");
const ENTRY: &str = "import lifecycle
import pank/lifecycle as l

pub fn command(event: l.HookEvent) -> l.Plan {
  lifecycle.command(event)
}

pub fn result(input: #(l.HookEvent, l.HookOutput)) -> l.Judgment {
  lifecycle.result(input.0, input.1)
}";

pub const LIFECYCLE: Contract<Request, Reply> = Contract {
    modules: |source| {
        vec![
            host::module("pank/lifecycle", SOURCE),
            host::module("lifecycle", source),
            host::module("pank_entry", ENTRY),
        ]
    },
    request: super::Request::Lifecycle,
    reply: std::marker::PhantomData,
};

pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::variants(
        module,
        "HookEvent",
        &[("Input", &[]), ("Tool", &["name: String"]), ("Stop", &[])],
    )?;
    schema::variants(
        module,
        "Plan",
        &[
            ("Skip", &[]),
            (
                "Run",
                &[
                    "directories: List(String)",
                    "program: String",
                    "arguments: List(String)",
                    "timeout_seconds: Int",
                    "tool: String",
                ],
            ),
        ],
    )?;
    schema::variants(
        module,
        "HookOutput",
        &[
            ("Empty", &[]),
            ("ToolDecision", &["block: Bool", "reason: String"]),
            ("StatusWarning", &["reason: String"]),
            ("Plain", &["text: String"]),
            ("Malformed", &["raw: String"]),
        ],
    )?;
    schema::variants(
        module,
        "Judgment",
        &[
            ("Allow", &[]),
            ("Deny", &["reason: String"]),
            ("Warn", &["message: String"]),
        ],
    )
}

fn encode_event(event: &HookEvent) -> Value {
    match event {
        HookEvent::Input => variant(0, []),
        HookEvent::Tool(name) => variant(1, [text(name)]),
        HookEvent::Stop => variant(2, []),
    }
}

fn encode_output(output: &HookOutput) -> Value {
    match output {
        HookOutput::Empty => variant(0, []),
        HookOutput::ToolDecision { block, reason } => {
            variant(1, [Value::Boolean(*block), text(reason)])
        }
        HookOutput::StatusWarning(reason) => variant(2, [text(reason)]),
        HookOutput::Plain(content) => variant(3, [text(content)]),
        HookOutput::Malformed(raw) => variant(4, [text(raw)]),
    }
}

fn record(item: &Value) -> Result<(usize, &[Value]), String> {
    let Value::Record(record) = item else {
        let reason = "Expected a lifecycle record".into();
        return Err(reason);
    };
    Ok((record.shape.index, &record.fields))
}

fn strings(items: &Value, nonempty: bool) -> Result<Vec<String>, String> {
    let Value::List(list) = items else {
        let reason = "Expected a list of strings".into();
        return Err(reason);
    };
    run::items(list)
        .map(|item| {
            let Value::Text(value) = item else {
                let reason = "Expected string element".into();
                return Err(reason);
            };
            if nonempty && value.trim().is_empty() {
                let reason = "Hook directory cannot be blank".into();
                return Err(reason);
            }
            let text = value.to_string();
            Ok(text)
        })
        .collect()
}

fn decode_plan(item: &Value) -> Result<Plan, String> {
    match record(item)? {
        (0, []) => Ok(Plan::Skip),
        (
            1,
            [
                directories,
                Value::Text(program),
                arguments,
                Value::Integer(timeout),
                Value::Text(tool),
            ],
        ) => {
            if program.trim().is_empty() {
                let reason = "Hook program cannot be blank".into();
                return Err(reason);
            }
            let Ok(timeout_seconds @ 1..=86_400) = u64::try_from(*timeout) else {
                let reason = "Hook timeout must be 1 to 86400 seconds".into();
                return Err(reason);
            };
            Ok(Plan::Run {
                directories: strings(directories, true)?,
                program: program.to_string(),
                arguments: strings(arguments, false)?,
                timeout_seconds,
                tool: tool.to_string(),
            })
        }
        _ => {
            let reason = "Invalid lifecycle Plan".into();
            Err(reason)
        }
    }
}

fn decode_judgment(item: &Value) -> Result<Judgment, String> {
    match record(item)? {
        (0, []) => Ok(Judgment::Allow),
        (1, [Value::Text(reason)]) => {
            let text = reason.to_string();
            let decision = Judgment::Deny(text);
            Ok(decision)
        }
        (2, [Value::Text(message)]) => {
            let text = message.to_string();
            let decision = Judgment::Warn(text);
            Ok(decision)
        }
        _ => {
            let reason = "Invalid lifecycle Judgment".into();
            Err(reason)
        }
    }
}

pub(super) fn answer(
    program: &run::Program,
    modules: &[Module],
    request: Request,
) -> Result<Reply, String> {
    match request {
        Request::Command(event) => {
            let input = encode_event(&event);
            let reply = boundary::enter(program, modules, "command", input)?;
            decode_plan(&reply).map(Reply::Command)
        }
        Request::Result { event, output } => {
            let fields = [encode_event(&event), encode_output(&output)].into();
            let input = Value::Tuple(fields);
            let reply = boundary::enter(program, modules, "result", input)?;
            decode_judgment(&reply).map(Reply::Result)
        }
    }
}
