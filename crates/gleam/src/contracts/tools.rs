use super::{Contract, document};
use crate::{
    Module,
    boundary::{self, count, text, variant},
    host,
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

#[derive(Serialize, Deserialize)]
pub enum Strategy {
    Exact,
    Hashline,
    Patch,
    All,
}

#[derive(Serialize, Deserialize)]
pub enum Event {
    Registry(Strategy),
    Phase(String),
    Roles(Json),
    Delegation(Json),
    Delegate {
        name: String,
        arguments: Json,
    },
    ResultOf {
        name: String,
        arguments: Json,
        response: Json,
    },
    Instructions {
        omitted: String,
        prompt: String,
    },
    Schedule {
        calls: u32,
        messages: u32,
    },
    Round {
        calls: u32,
        messages: u32,
    },
    JobRequest {
        arguments: Json,
        running: u32,
    },
    JobNotice(String),
    WorkerFailure(Json),
    WorkerShutdown {
        id: String,
        messages: Json,
        role: String,
    },
    WorkerNotice(Json),
    Timeout,
    JobCommand {
        route: String,
        arguments: Json,
    },
    JobComplete {
        row: Json,
        mode: String,
    },
    JobFeedback(Json),
    Delivery(String),
    Alert {
        kind: String,
        reference: String,
        line: String,
    },
    ShellResult(Json),
    SummaryRules,
    Summary(Json),
    LogReference(String),
    LogHeading {
        path: String,
        cursor: String,
        editing: bool,
        query: String,
        message: String,
    },
    LogKey {
        key: String,
        editing: bool,
    },
    LogErrors,
    Startup,
    Describe {
        server: String,
        tool: Json,
    },
    Assignment {
        scope: String,
        verification: String,
    },
    Received {
        server: String,
        response: Json,
    },
}

const ENTRY: &str = "import pank/scenario
import pank/sample_log
import policy
import pank/tools
import pank/document
pub fn handle(event: tools.Event) -> document.Json { policy.handle(event) }
pub fn scenarios(_:Nil)->List(scenario.Scenario(#(List(String), tools.Event))){sample_log.log()}";

pub const POLICY: Contract<Event, Json> = Contract {
    modules: |source| {
        vec![
            host::module(
                "pank/document",
                include_str!("../../../../extensions/src/pank/document.gleam"),
            ),
            host::module(
                "pank/tools",
                include_str!("../../../../extensions/src/pank/tools.gleam"),
            ),
            host::module(
                "pank/scenario",
                include_str!("../../../../extensions/src/pank/scenario.gleam"),
            ),
            host::module(
                "pank/sample_log",
                include_str!("../../../../extensions/src/pank/sample_log.gleam"),
            ),
            host::module("policy", source),
            host::module("pank_entry", ENTRY),
        ]
    },
    request: |event| {
        let input = Box::new(event);
        super::Request::Tools(input)
    },
    reply: std::marker::PhantomData,
};
pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    const JSON: &str = "pank/document.Json";
    schema::variants(
        module,
        "Strategy",
        &[
            ("Exact", &[]),
            ("Hashline", &[]),
            ("Patch", &[]),
            ("All", &[]),
        ],
    )?;
    schema::variants(
        module,
        "Event",
        &[
            ("Registry", &["strategy: Strategy"]),
            ("Phase", &["String"]),
            ("Roles", &[JSON]),
            ("Delegation", &[JSON]),
            (
                "Delegate",
                &["name: String", "arguments: pank/document.Json"],
            ),
            (
                "ResultOf",
                &[
                    "name: String",
                    "arguments: pank/document.Json",
                    "response: pank/document.Json",
                ],
            ),
            ("Instructions", &["omitted: String", "prompt: String"]),
            ("Schedule", &["calls: Int", "messages: Int"]),
            ("Round", &["calls: Int", "messages: Int"]),
            (
                "JobRequest",
                &["arguments: pank/document.Json", "running: Int"],
            ),
            ("JobNotice", &["String"]),
            ("WorkerFailure", &[JSON]),
            (
                "WorkerShutdown",
                &["id: String", "messages: pank/document.Json", "role: String"],
            ),
            ("WorkerNotice", &[JSON]),
            ("Timeout", &[]),
            (
                "JobCommand",
                &["route: String", "arguments: pank/document.Json"],
            ),
            ("JobComplete", &["row: pank/document.Json", "mode: String"]),
            ("JobFeedback", &[JSON]),
            ("Delivery", &["String"]),
            (
                "Alert",
                &["kind: String", "reference: String", "line: String"],
            ),
            ("ShellResult", &[JSON]),
            ("SummaryRules", &[]),
            ("Summary", &[JSON]),
            ("LogReference", &["String"]),
            (
                "LogHeading",
                &[
                    "path: String",
                    "cursor: String",
                    "editing: Bool",
                    "query: String",
                    "message: String",
                ],
            ),
            ("LogKey", &["key: String", "editing: Bool"]),
            ("LogErrors", &[]),
            ("Startup", &[]),
            ("Describe", &["server: String", "tool: pank/document.Json"]),
            (
                "Received",
                &["server: String", "response: pank/document.Json"],
            ),
            ("Assignment", &["scope: String", "verification: String"]),
        ],
    )
}
fn encode(event: Event) -> Result<Value, String> {
    use document::encode as json;
    let data = match event {
        Event::Registry(strategy) => {
            let choice = match strategy {
                Strategy::Exact => variant(0, []),
                Strategy::Hashline => variant(1, []),
                Strategy::Patch => variant(2, []),
                Strategy::All => variant(3, []),
            };
            variant(0, [choice])
        }
        Event::Phase(label) => variant(1, [text(&label)]),
        Event::Roles(names) => variant(2, [json(&names)?]),
        Event::Delegation(roles) => variant(3, [json(&roles)?]),
        Event::Delegate { name, arguments } => variant(4, [text(&name), json(&arguments)?]),
        Event::ResultOf {
            name,
            arguments,
            response,
        } => variant(5, [text(&name), json(&arguments)?, json(&response)?]),
        Event::Instructions { omitted, prompt } => variant(6, [text(&omitted), text(&prompt)]),
        Event::Schedule { calls, messages } => variant(7, [count(calls), count(messages)]),
        Event::Round { calls, messages } => variant(8, [count(calls), count(messages)]),
        Event::JobRequest { arguments, running } => variant(9, [json(&arguments)?, count(running)]),
        Event::JobNotice(report) => variant(10, [text(&report)]),
        Event::WorkerFailure(event) => variant(11, [json(&event)?]),
        Event::WorkerShutdown { id, messages, role } => {
            variant(12, [text(&id), json(&messages)?, text(&role)])
        }
        Event::WorkerNotice(event) => variant(13, [json(&event)?]),
        Event::Timeout => variant(14, []),
        Event::JobCommand { route, arguments } => variant(15, [text(&route), json(&arguments)?]),
        Event::JobComplete { row, mode } => variant(16, [json(&row)?, text(&mode)]),
        Event::JobFeedback(event) => variant(17, [json(&event)?]),
        Event::Delivery(mode) => variant(18, [text(&mode)]),
        Event::Alert {
            kind,
            reference,
            line,
        } => variant(19, [text(&kind), text(&reference), text(&line)]),
        Event::ShellResult(row) => variant(20, [json(&row)?]),
        Event::SummaryRules => variant(21, []),
        Event::Summary(sample) => variant(22, [json(&sample)?]),
        Event::LogReference(path) => variant(23, [text(&path)]),
        Event::LogHeading {
            path,
            cursor,
            editing,
            query,
            message,
        } => variant(
            24,
            [
                text(&path),
                text(&cursor),
                Value::Boolean(editing),
                text(&query),
                text(&message),
            ],
        ),
        Event::LogKey { key, editing } => variant(25, [text(&key), Value::Boolean(editing)]),
        Event::LogErrors => variant(26, []),
        Event::Startup => variant(27, []),
        Event::Describe { server, tool } => variant(28, [text(&server), json(&tool)?]),
        Event::Received { server, response } => variant(29, [text(&server), json(&response)?]),
        Event::Assignment {
            scope,
            verification,
        } => variant(30, [text(&scope), text(&verification)]),
    };
    Ok(data)
}
pub(super) fn answer(
    program: &run::Program,
    modules: &[Module],
    event: Event,
) -> Result<Json, String> {
    let input = encode(event)?;
    handle(program, modules, input)
}
pub(super) fn handle(
    program: &run::Program,
    modules: &[Module],
    input: Value,
) -> Result<Json, String> {
    let reply = boundary::enter(program, modules, "handle", input)?;
    document::decode(&reply)
}

pub const LOG: Contract<(), std::sync::Arc<super::scenario::Catalog>> = Contract {
    modules: POLICY.modules,
    request: |()| super::Request::Scenarios(super::scenario::Surface::Log),
    reply: std::marker::PhantomData,
};
