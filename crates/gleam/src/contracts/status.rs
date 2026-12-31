use super::{
    Contract, Request,
    sources::{self, Fact},
};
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
    pub cache: Cache,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Cache {
    Unknown,
    Measured(#[serde(deserialize_with = "measurement")] Measurement),
    Miss(std::num::NonZeroU32),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Measurement {
    cached: u32,
    input: std::num::NonZeroU32,
}

fn measurement<'de, D: serde::Deserializer<'de>>(decoder: D) -> Result<Measurement, D::Error> {
    #[derive(Deserialize)]
    struct Counts {
        cached: u32,
        input: std::num::NonZeroU32,
    }
    let counts = Counts::deserialize(decoder)?;
    measure(counts.cached, counts.input)
        .ok_or_else(|| serde::de::Error::custom("Cached tokens exceed input tokens"))
}

pub const fn zero(input: std::num::NonZeroU32) -> Cache {
    Cache::Measured(Measurement { cached: 0, input })
}

pub fn measure(cached: u32, input: std::num::NonZeroU32) -> Option<Measurement> {
    (cached <= input.get()).then_some(Measurement { cached, input })
}

pub const fn counts(value: Measurement) -> (u32, std::num::NonZeroU32) {
    (value.cached, value.input)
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
    pub files: sources::Facts,
    pub published: sources::Facts,
}

pub(super) const SOURCE: &str = include_str!("../../../../extensions/src/pank/status.gleam");
const ENTRY: &str = "import pank/scenario
import pank/sample_status
import statusline
import pank/status
pub fn render(data:status.Status) -> status.Rows {statusline.render(data)}
pub fn scenarios(_: Nil) -> List(scenario.Scenario(status.Status)) { sample_status.statusline() }";

pub const VIEW: Contract<Status, Rows> = Contract {
    modules: |source| {
        vec![
            host::module("pank/facts", host::FACTS),
            host::module("pank/sources", sources::SOURCE),
            host::module("pank/status", SOURCE),
            host::module(
                "pank/scenario",
                include_str!("../../../../extensions/src/pank/scenario.gleam"),
            ),
            host::module(
                "pank/sample_status",
                include_str!("../../../../extensions/src/pank/sample_status.gleam"),
            ),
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

const USAGE: [Field<Usage>; 2] = [
    ("input: Optional(Int)", |u| optional(u.input, count)),
    ("cache: Cache", |u| match u.cache {
        Cache::Unknown => variant(0, []),
        Cache::Measured(Measurement { cached, input }) => {
            let total = input.get();
            variant(1, [count(cached), count(total)])
        }
        Cache::Miss(input) => {
            let total = input.get();
            variant(2, [count(total)])
        }
    }),
];
const WINDOW: [Field<Window>; 2] = [
    ("used_millionths: Int", |w| {
        let used = (w.used * 1_000_000.0).round() as i64;
        count(used)
    }),
    ("minutes: Optional(Int)", |w| optional(w.minutes, count)),
];
pub(super) fn fact((name, value): (&String, &Fact)) -> Value {
    let data = match value {
        Fact::Missing => variant(0, []),
        Fact::Invalid => variant(1, []),
        Fact::Ready { completed, total } => variant(2, [count(*completed), count(*total)]),
        Fact::Text { value } => variant(3, [text(value)]),
    };
    variant(0, [text(name), data])
}
fn window(w: &Window) -> Value {
    schema::encode(w, WINDOW)
}
pub(super) const STATUS: [Field<Status>; 22] = [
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
    ("files: List(Fact)", |s| {
        let values = s.files.iter().map(fact);
        run::list(values, None)
    }),
    ("published: List(Fact)", |s| {
        let values = s.published.iter().map(fact);
        run::list(values, None)
    }),
    ("model_parts: List(String)", |s| {
        let items = domain::model_name(&s.facts.model).split('-').map(text);
        run::list(items, None)
    }),
];

pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::record(module, "Timing", super::cache::TIMING)?;
    schema::variants(
        module,
        "CacheNotice",
        &[
            ("Hidden", &[]),
            ("Expired", &["target: String", "text: String"]),
        ],
    )?;
    schema::record(module, "Status", STATUS)?;
    schema::record(module, "Window", WINDOW)?;
    schema::variants(
        module,
        "Fact",
        &[("Fact", &["name: String", "value: pank/sources.Fact"])],
    )?;
    schema::record(module, "Usage", USAGE)?;
    schema::variants(
        module,
        "Cache",
        &[
            ("Unknown", &[]),
            ("Measured", &["cached: Int", "input: Int"]),
            ("Miss", &["input: Int"]),
        ],
    )?;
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
    snapshot(program, modules, input)
}

pub(super) fn snapshot(
    program: &run::Program,
    modules: &[Module],
    input: Value,
) -> Result<Rows, String> {
    let result = boundary::enter(program, modules, "render", input)?;
    boundary::rows(result)
}
