use super::sources::{self, Fact};
use crate::{
    boundary::{self, count, optional, text, variant},
    domain::{self, Facts},
    run::{self, Value},
    schema::{self, Field},
};
use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation as _;

pub(super) const STATUS_SOURCE: &str = include_str!("../../../../extensions/src/pank/status.gleam");

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CacheWindow {
    pub provider: String,
    pub cached: bool,
    pub lifetime: u64,
    pub last_activity: u64,
    pub now: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct MessageRow {
    pub target: String,
    pub text: String,
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Timing {
    pub window: CacheWindow,
    pub input_tokens: Option<u32>,
    pub reference_min_tokens: u32,
}

pub(super) fn natural(value: u64) -> Value {
    let maximum = i64::MAX.cast_unsigned();
    let bounded = value.min(maximum).cast_signed();
    Value::Integer(bounded)
}

pub(super) const CACHE_WINDOW: [Field<CacheWindow>; 5] = [
    ("provider: String", |w| text(&w.provider)),
    ("cached: Bool", |w| Value::Boolean(w.cached)),
    ("lifetime: Int", |w| natural(w.lifetime)),
    ("last_activity: Int", |w| natural(w.last_activity)),
    ("now: Int", |w| natural(w.now)),
];

pub(super) const TIMING: [Field<Timing>; 7] = [
    ("provider: String", |t| text(&t.window.provider)),
    ("cached: Bool", |t| Value::Boolean(t.window.cached)),
    ("last_activity: Int", |t| natural(t.window.last_activity)),
    ("lifetime: Int", |t| natural(t.window.lifetime)),
    ("now: Int", |t| natural(t.window.now)),
    ("input_tokens: Optional(Int)", |t| {
        optional(t.input_tokens, count)
    }),
    ("reference_min_tokens: Int", |t| {
        count(t.reference_min_tokens)
    }),
];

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
pub struct Billable {
    pub model: String,
    pub utc_hour_of_week: u64,
    pub uncached: u64,
    pub cached: u64,
    pub output: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub billable: Vec<Billable>,
    pub balance: Option<String>,
    pub utc_hour_of_week: Option<u64>,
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
const BILLABLE: [Field<Billable>; 5] = [
    ("model: String", |b| text(&b.model)),
    ("utc_hour_of_week: Int", |b| natural(b.utc_hour_of_week)),
    ("uncached: Int", |b| natural(b.uncached)),
    ("cached: Int", |b| natural(b.cached)),
    ("output: Int", |b| natural(b.output)),
];
pub(super) const STATUS: [Field<Status>; 25] = [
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
    ("billable: List(Billable)", |s| {
        let values = s.billable.iter().map(|b| schema::encode(b, BILLABLE));
        run::list(values, None)
    }),
    ("balance: Optional(String)", |s| {
        let amount = s.balance.as_deref();
        optional(amount, text)
    }),
    ("utc_hour_of_week: Optional(Int)", |s| {
        optional(s.utc_hour_of_week, natural)
    }),
];

pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::record(module, "Timing", TIMING)?;
    schema::variants(
        module,
        "SessionContext",
        &[
            ("Unavailable", &[]),
            ("Active", &["timing: Timing", "window: Int"]),
            ("Budget", &["input: Int", "added: Int", "window: Int"]),
            (
                "ModelChanged",
                &[
                    "previous: String",
                    "selected: String",
                    "input_tokens: Optional(Int)",
                    "reference_min_tokens: Int",
                    "window: Int",
                ],
            ),
        ],
    )?;
    schema::variants(
        module,
        "NextContext",
        &[
            ("Continue", &[]),
            ("Reference", &["target: String", "text: String"]),
            ("Compact", &["target: String", "text: String"]),
        ],
    )?;
    schema::record(module, "Billable", BILLABLE)?;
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
