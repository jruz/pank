use super::{Contract, Request};
use crate::{
    Module,
    boundary::{self, count, optional, text, variant},
    domain::{self, Facts, Rows},
    host,
    run::{self, Value},
    schema::{self, Field},
};
use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation as _;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Hook {
    Pending(String),
    Success(String),
    Failure(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub used: f64,
    pub minutes: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    pub input: Option<u32>,
    pub cached: Option<u32>,
    pub missed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub facts: Facts,
    pub label: String,
    pub effort: String,
    pub modes: Vec<String>,
    pub context: Option<u32>,
    pub usage: Option<Usage>,
    pub short: Option<Window>,
    pub long: Option<Window>,
    pub state: String,
    pub phase: String,
    pub path: String,
    pub has_input: bool,
    pub processes: i64,
    pub worker_jobs: i64,
    pub agents: i64,
    pub hook: Option<Hook>,
    pub account: Option<String>,
    pub unread: Option<i64>,
    pub watches: Vec<bool>,
    pub plan: Option<Plan>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub state: String,
    pub completed: Option<i64>,
    pub total: Option<i64>,
}

const SOURCE: &str = include_str!("../../../../extensions/src/pank/status.gleam");
const ENTRY: &str = "import statusline
import pank/status
pub fn render(data:status.Status) -> status.Rows {statusline.render(data)}";

pub const VIEW: Contract<Status, Rows> = Contract {
    modules: |source| {
        vec![
            host::module("pank/facts", host::FACTS),
            host::module("pank/status", SOURCE),
            host::module("statusline", source),
            host::module("pank_entry", ENTRY),
        ]
    },
    reply: std::marker::PhantomData,
    request: |data| {
        let data = Box::new(data);
        Request::Status(data)
    },
};

fn hook(value: &Option<Hook>) -> Value {
    match value {
        None => variant(0, []),
        Some(Hook::Pending(name)) => variant(1, [text(name)]),
        Some(Hook::Success(name)) => variant(2, [text(name)]),
        Some(Hook::Failure(name)) => variant(3, [text(name)]),
    }
}

const USAGE: [Field<Usage>; 3] = [
    ("input: Optional(Int)", |u| optional(u.input, count)),
    ("cached: Optional(Int)", |u| optional(u.cached, count)),
    ("missed: Bool", |u| Value::Boolean(u.missed)),
];
const WINDOW: [Field<Window>; 2] = [
    ("used_millionths: Int", |w| {
        let used = (w.used * 1_000_000.0).round() as i64;
        count(used)
    }),
    ("minutes: Optional(Int)", |w| optional(w.minutes, count)),
];
const PLAN: [Field<Plan>; 3] = [
    ("state: String", |p| text(&p.state)),
    ("completed: Optional(Int)", |p| optional(p.completed, count)),
    ("total: Optional(Int)", |p| optional(p.total, count)),
];
fn window(w: &Window) -> Value {
    schema::encode(w, WINDOW)
}
const STATUS: [Field<Status>; 23] = [
    ("facts: pank/facts.Facts", |s| boundary::facts(&s.facts)),
    ("label: String", |s| text(&s.label)),
    ("effort: String", |s| text(&s.effort)),
    ("letters: List(String)", |s| {
        let items = s.effort.graphemes(true).map(text);
        run::list(items, None)
    }),
    ("modes: List(String)", |s| {
        let items = s.modes.iter().map(|m| text(m));
        run::list(items, None)
    }),
    ("context: Optional(Int)", |s| optional(s.context, count)),
    ("usage: Optional(Usage)", |s| {
        let data = s.usage.as_ref();
        optional(data, |u| schema::encode(u, USAGE))
    }),
    ("short: Optional(Window)", |s| {
        let data = s.short.as_ref();
        optional(data, window)
    }),
    ("long: Optional(Window)", |s| {
        let data = s.long.as_ref();
        optional(data, window)
    }),
    ("state: String", |s| text(&s.state)),
    ("phase: String", |s| text(&s.phase)),
    ("path: String", |s| text(&s.path)),
    ("folders: List(String)", |s| {
        let items = s.path.rsplit('/').filter(|part| !part.is_empty()).map(text);
        run::list(items, None)
    }),
    ("has_input: Bool", |s| Value::Boolean(s.has_input)),
    ("processes: Int", |s| count(s.processes)),
    ("worker_jobs: Int", |s| count(s.worker_jobs)),
    ("agents: Int", |s| count(s.agents)),
    ("hook: Hook", |s| hook(&s.hook)),
    ("account: Optional(String)", |s| {
        let data = s.account.as_deref();
        optional(data, text)
    }),
    ("unread: Optional(Int)", |s| optional(s.unread, count)),
    ("watches: List(Bool)", |s| {
        let items = s.watches.iter().copied().map(Value::Boolean);
        run::list(items, None)
    }),
    ("plan: Optional(Plan)", |s| {
        let data = s.plan.as_ref();
        optional(data, |p| schema::encode(p, PLAN))
    }),
    ("model_parts: List(String)", |s| {
        let items = domain::model_name(&s.facts.model).split('-').map(text);
        run::list(items, None)
    }),
];

pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::record(module, "Status", STATUS)?;
    schema::record(module, "Window", WINDOW)?;
    schema::record(module, "Plan", PLAN)?;
    schema::record(module, "Usage", USAGE)?;
    schema::variants(module, "Optional", &[("Absent", &[]), ("Present", &["a"])])?;
    schema::variants(
        module,
        "Hook",
        &[
            ("Idle", &[]),
            ("Pending", &["String"]),
            ("Success", &["String"]),
            ("Failure", &["String"]),
        ],
    )?;
    schema::variants(
        module,
        "Cell",
        &[
            ("Fixed", &["Int", "String", "String"]),
            ("Remaining", &["String", "String"]),
        ],
    )
}

pub(super) fn render(
    program: &run::Program,
    modules: &[Module],
    data: &Status,
) -> Result<Rows, String> {
    let input = schema::encode(data, STATUS);
    let result = boundary::enter(program, modules, "render", input)?;
    boundary::rows(result)
}
