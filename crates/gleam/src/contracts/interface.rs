use super::{Contract, Request, ui_schema};
use crate::{
    Module,
    boundary::{self, count, optional, text, variant},
    host,
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Prompt {
    pub mode: String,
    pub armed: String,
    pub working: bool,
}
#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Destination {
    Chat,
    Hidden,
    Tools,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Interface {
    pub complete: Destination,
    pub settled: Destination,
    pub internal_role: String,
    pub reference: String,
    pub resume: String,
    pub roster: String,
    pub worker_limit: usize,
    pub border: String,
    pub loading: String,
    pub error_color: String,
    pub interrupt_workers: String,
    pub interrupt: String,
    pub selection: String,
    pub selection_style: String,
    pub pending: Vec<String>,
    pub overflow: String,
    pub failed: String,
    pub copied: String,
    pub exit: String,
    pub closing: String,
    pub cancelled: String,
    pub prompt: String,
}
#[derive(Serialize, Deserialize)]
pub enum Event {
    Reloaded(String),
    Reload(String),
    Sessions(String),
    Reference(String),
    Resume(String),
    Checkpoint(String),
    Reset(String),
    Startup(String),
    Selection(String),
    Save(String),
    Continued(Option<u32>),
    Oversized,
    Handoff(String),
    Turn,
    Manual(Option<u32>),
    Agent(Option<u32>),
    Budget(Option<u32>),
}
const SOURCE: &str = include_str!("../../../../extensions/src/pank/interface.gleam");
const ENTRY: &str = "import pank/scenario
import pank/sample_interface
import interface
import pank/interface as i
pub fn render(data:i.Prompt)->i.Interface{interface.render(data)}
pub fn feedback(event:i.Event)->String{interface.feedback(event)}
pub fn scenarios(_: Nil) -> List(scenario.Scenario(i.Prompt)) { sample_interface.interface() }
pub fn notices(_: Nil) -> List(scenario.Scenario(i.Event)) { sample_interface.notices() }";
fn modules(source: &str) -> Vec<Module> {
    vec![
        host::module("pank/facts", host::FACTS),
        host::module("pank/sources", super::sources::SOURCE),
        host::module("pank/status", ui_schema::STATUS_SOURCE),
        host::module("pank/interface", SOURCE),
        host::module(
            "pank/scenario",
            include_str!("../../../../extensions/src/pank/scenario.gleam"),
        ),
        host::module(
            "pank/sample_interface",
            include_str!("../../../../extensions/src/pank/sample_interface.gleam"),
        ),
        host::module("interface", source),
        host::module("pank_entry", ENTRY),
    ]
}
pub const VIEW: Contract<Prompt, Option<Interface>> = Contract {
    modules,
    request: Request::Interface,
    reply: std::marker::PhantomData,
};
pub const FEEDBACK: Contract<Event, String> = Contract {
    modules,
    request: Request::Feedback,
    reply: std::marker::PhantomData,
};
const PROMPT: [schema::Field<Prompt>; 3] = [
    ("mode: String", |p| text(&p.mode)),
    ("armed: String", |p| text(&p.armed)),
    ("working: Bool", |p| Value::Boolean(p.working)),
];
pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::record(module, "Prompt", PROMPT)?;
    schema::variants(module, "Tokens", &[("Unknown", &[]), ("Count", &["Int"])])?;
    schema::variants(
        module,
        "Event",
        &[
            ("Reloaded", &["String"]),
            ("Reload", &["String"]),
            ("Sessions", &["String"]),
            ("Reference", &["String"]),
            ("Resume", &["String"]),
            ("Checkpoint", &["String"]),
            ("Reset", &["String"]),
            ("Startup", &["String"]),
            ("Selection", &["String"]),
            ("Save", &["String"]),
            ("Continued", &["Tokens"]),
            ("Oversized", &[]),
            ("Handoff", &["String"]),
            ("Turn", &[]),
            ("Manual", &["Tokens"]),
            ("Agent", &["Tokens"]),
            ("Budget", &["Tokens"]),
        ],
    )?;
    schema::variants(
        module,
        "Destination",
        &[("Chat", &[]), ("Hidden", &[]), ("Tools", &[])],
    )?;
    schema::variants(
        module,
        "Interface",
        &[(
            "Interface",
            &[
                "complete: Destination",
                "settled: Destination",
                "internal_role: String",
                "reference: String",
                "resume: String",
                "roster: String",
                "worker_limit: Int",
                "border: String",
                "loading: String",
                "error_color: String",
                "interrupt_workers: String",
                "interrupt: String",
                "selection: String",
                "selection_style: String",
                "pending: List(String)",
                "overflow: String",
                "failed: String",
                "copied: String",
                "exit: String",
                "closing: String",
                "cancelled: String",
                "prompt: String",
            ],
        )],
    )
}
fn event(input: Event) -> Value {
    match input {
        Event::Reloaded(s) => variant(0, [text(&s)]),
        Event::Reload(s) => variant(1, [text(&s)]),
        Event::Sessions(s) => variant(2, [text(&s)]),
        Event::Reference(s) => variant(3, [text(&s)]),
        Event::Resume(s) => variant(4, [text(&s)]),
        Event::Checkpoint(s) => variant(5, [text(&s)]),
        Event::Reset(s) => variant(6, [text(&s)]),
        Event::Startup(s) => variant(7, [text(&s)]),
        Event::Selection(s) => variant(8, [text(&s)]),
        Event::Save(s) => variant(9, [text(&s)]),
        Event::Continued(n) => variant(10, [optional(n, count)]),
        Event::Oversized => variant(11, []),
        Event::Handoff(s) => variant(12, [text(&s)]),
        Event::Turn => variant(13, []),
        Event::Manual(n) => variant(14, [optional(n, count)]),
        Event::Agent(n) => variant(15, [optional(n, count)]),
        Event::Budget(n) => variant(16, [optional(n, count)]),
    }
}
fn string(value: &Value) -> Result<String, String> {
    let Value::Text(s) = value else {
        return {
            let reason = "Expected interface text".into();
            Err(reason)
        };
    };
    let value = s.to_string();
    Ok(value)
}
fn destination(value: &Value) -> Result<Destination, String> {
    let Value::Record(r) = value else {
        return {
            let reason = "Expected destination".into();
            Err(reason)
        };
    };
    match r.shape.index {
        0 => Ok(Destination::Chat),
        1 => Ok(Destination::Hidden),
        2 => Ok(Destination::Tools),
        _ => {
            let reason = "Invalid destination".into();
            Err(reason)
        }
    }
}
pub(super) fn feedback(
    program: &run::Program,
    modules: &[Module],
    input: Event,
) -> Result<String, String> {
    let data = event(input);
    notice(program, modules, data)
}
pub(super) fn notice(
    program: &run::Program,
    modules: &[Module],
    data: Value,
) -> Result<String, String> {
    let reply = boundary::enter(program, modules, "feedback", data)?;
    string(&reply)
}
pub(super) fn render(
    program: &run::Program,
    modules: &[Module],
    prompt: &Prompt,
) -> Result<Option<Interface>, String> {
    let input = schema::encode(prompt, PROMPT);
    snapshot(program, modules, input)
}

pub(super) fn snapshot(
    program: &run::Program,
    modules: &[Module],
    input: Value,
) -> Result<Option<Interface>, String> {
    let Value::Record(r) = boundary::enter(program, modules, "render", input)? else {
        return {
            let reason = "Expected interface".into();
            Err(reason)
        };
    };
    let [
        complete,
        settled,
        internal_role,
        reference,
        resume,
        roster,
        Value::Integer(limit),
        border,
        loading,
        error_color,
        interrupt_workers,
        interrupt,
        selection,
        selection_style,
        Value::List(pending),
        overflow,
        failed,
        copied,
        exit,
        closing,
        cancelled,
        prompt,
    ] = r.fields.as_ref()
    else {
        return {
            let reason = "Invalid interface".into();
            Err(reason)
        };
    };
    let settings = Interface {
        complete: destination(complete)?,
        settled: destination(settled)?,
        internal_role: string(internal_role)?,
        reference: string(reference)?,
        resume: string(resume)?,
        roster: string(roster)?,
        worker_limit: usize::try_from(*limit).map_err(|e| e.to_string())?,
        border: string(border)?,
        loading: string(loading)?,
        error_color: string(error_color)?,
        interrupt_workers: string(interrupt_workers)?,
        interrupt: string(interrupt)?,
        selection: string(selection)?,
        selection_style: string(selection_style)?,
        pending: run::items(pending).map(string).collect::<Result<_, _>>()?,
        overflow: string(overflow)?,
        failed: string(failed)?,
        copied: string(copied)?,
        exit: string(exit)?,
        closing: string(closing)?,
        cancelled: string(cancelled)?,
        prompt: string(prompt)?,
    };
    let result = Some(settings);
    Ok(result)
}
