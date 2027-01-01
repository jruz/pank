use crate::{
    boundary::{self, count, optional, text, variant},
    primitives::{self, Module},
    run::{self, Value},
    schema::{self, Field},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    num::{NonZeroI64, NonZeroUsize},
};

pub const SOURCE: &str = include_str!("../../../../extensions/src/context.gleam");
pub(super) const TYPES: &str = include_str!("../../../../extensions/src/pank/context.gleam");
const STATUS: &str = include_str!("../../../../extensions/src/pank/status.gleam");
const ENTRY: &str = "import pank/scenario
import pank/sample_context
import context
import pank/context as c
pub fn decide(event: c.Event) -> c.Decision { context.decide(event) }
pub fn heading(data: c.Heading) -> c.Panel { context.heading(data) }
pub fn card(data: c.Card) -> List(c.Span) { context.card(data) }
pub fn scenarios(_: Nil) -> List(scenario.Scenario(#(c.Heading, List(c.Card)))) { sample_context.context() }
pub fn notices(_:Nil)->List(scenario.Scenario(c.Event)){sample_context.notices()}";
pub fn modules(source: &str) -> Vec<Module> {
    vec![
        primitives::module("pank/facts", primitives::FACTS),
        primitives::module("pank/sources", super::sources::SOURCE),
        primitives::module("pank/status", STATUS),
        primitives::module("pank/context", TYPES),
        primitives::module(
            "pank/scenario",
            include_str!("../../../../extensions/src/pank/scenario.gleam"),
        ),
        primitives::module(
            "pank/sample_context",
            include_str!("../../../../extensions/src/pank/sample_context.gleam"),
        ),
        primitives::module("context", source),
        primitives::module("pank_entry", ENTRY),
    ]
}

#[derive(Serialize, Deserialize)]
pub(crate) enum Input {
    Policy(Event),
    View(Overlay),
}

#[derive(Serialize, Deserialize)]
pub struct Worker {
    session: String,
    role: String,
    state: String,
    cwd: String,
    message: String,
}
const WORKER: [Field<Worker>; 5] = [
    ("session: String", |w| text(&w.session)),
    ("role: String", |w| text(&w.role)),
    ("state: String", |w| text(&w.state)),
    ("cwd: String", |w| text(&w.cwd)),
    ("message: String", |w| text(&w.message)),
];

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "component", rename_all = "snake_case")]
pub enum Change {
    CacheKey,
    History,
    Instructions { files: Vec<String> },
    Model { from: String, to: String },
    Provider { from: String, to: String },
    Reasoning { from: String, to: String },
    Settings,
    Tools,
}
fn change(item: &Change) -> Value {
    match item {
        Change::CacheKey => variant(0, []),
        Change::History => variant(1, []),
        Change::Instructions { files } => variant(2, [strings(files)]),
        Change::Model { from, to } => variant(3, [text(from), text(to)]),
        Change::Provider { from, to } => variant(4, [text(from), text(to)]),
        Change::Reasoning { from, to } => variant(5, [text(from), text(to)]),
        Change::Settings => variant(6, []),
        Change::Tools => variant(7, []),
    }
}

#[derive(Serialize, Deserialize)]
pub struct Counts {
    pub input: Option<u32>,
    pub cached: Option<u32>,
    pub written: Option<u32>,
    pub output: Option<u64>,
    pub occupancy: Option<Occupancy>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Occupancy {
    pub used: u64,
    pub size: u64,
}
const OCCUPANCY: [Field<Occupancy>; 2] = [
    ("used: Int", |o| natural(o.used)),
    ("size: Int", |o| natural(o.size)),
];
const COUNTS: [Field<Counts>; 5] = [
    ("input: pank/status.Optional(Int)", |c| {
        optional(c.input, count)
    }),
    ("cached: pank/status.Optional(Int)", |c| {
        optional(c.cached, count)
    }),
    ("written: pank/status.Optional(Int)", |c| {
        optional(c.written, count)
    }),
    ("output: pank/status.Optional(Int)", |c| {
        optional(c.output, natural)
    }),
    ("occupancy: pank/status.Optional(Occupancy)", |c| {
        let value = c.occupancy.as_ref();
        optional(value, |o| schema::encode(o, OCCUPANCY))
    }),
];
#[derive(Serialize, Deserialize)]
pub struct Report {
    pub number: usize,
    pub usage: Option<Counts>,
    pub changed: Option<Vec<Change>>,
    pub restored: bool,
}
const REPORT: [Field<Report>; 4] = [
    ("number: Int", |r| size(r.number)),
    ("usage: pank/status.Optional(Counts)", |r| {
        let value = r.usage.as_ref();
        optional(value, |u| schema::encode(u, COUNTS))
    }),
    ("changed: pank/status.Optional(List(Change))", |r| {
        let value = r.changed.as_ref();
        optional(value, |changes| list(changes, change))
    }),
    ("restored: Bool", |r| Value::Boolean(r.restored)),
];

#[derive(Clone, Serialize, Deserialize)]
pub enum Speaker {
    User,
    Assistant,
    Call {
        call: String,
        name: String,
    },
    Result {
        call: String,
        status: Option<String>,
    },
}
fn speaker(s: &Speaker) -> Value {
    match s {
        Speaker::User => variant(0, []),
        Speaker::Assistant => variant(1, []),
        Speaker::Call { call, name } => variant(2, [text(call), text(name)]),
        Speaker::Result { call, status } => {
            let value = status.as_deref();
            variant(3, [text(call), optional(value, text)])
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub turn: usize,
    pub speaker: Speaker,
    pub continued: bool,
    pub text: String,
}
const ENTRY_FIELDS: [Field<Entry>; 4] = [
    ("turn: Int", |e| size(e.turn)),
    ("speaker: Speaker", |e| speaker(&e.speaker)),
    ("continued: Bool", |e| Value::Boolean(e.continued)),
    ("text: String", |e| text(&e.text)),
];
#[derive(Serialize, Deserialize)]
pub enum Match {
    Hit(Entry),
    Headline(usize, String),
}
#[derive(Serialize, Deserialize)]
pub struct Session {
    pub project: String,
    pub id: String,
    pub current: bool,
    pub age: u64,
    pub message: Match,
}
const SESSION: [Field<Session>; 5] = [
    ("project: String", |s| text(&s.project)),
    ("id: String", |s| text(&s.id)),
    ("current: Bool", |s| Value::Boolean(s.current)),
    ("age: Int", |s| natural(s.age)),
    ("message: Match", |s| match &s.message {
        Match::Hit(e) => variant(0, [schema::encode(e, ENTRY_FIELDS)]),
        Match::Headline(n, t) => variant(1, [size(*n), text(t)]),
    }),
];

#[derive(Serialize, Deserialize)]
pub enum Event {
    Instructions,
    RoleResume {
        role: String,
        id: String,
        jobs: Vec<u64>,
    },
    ResumeSaved {
        id: String,
        reader: String,
        workers: Vec<Worker>,
        jobs: Vec<u64>,
        reference: bool,
        entries: Vec<Entry>,
        older: bool,
        plan: Option<String>,
    },
    ReferencePrompt {
        id: String,
        message: String,
    },
    Support {
        provider: String,
        model: String,
        editing: bool,
    },
    Project {
        session: Option<String>,
        workers: Vec<Worker>,
        jobs: Vec<u64>,
    },
    Workflow {
        command: String,
        pending: bool,
        empty: bool,
    },
    Answer {
        continuation: bool,
        text: String,
    },
    Limit {
        input: u32,
        added: usize,
        window: std::num::NonZeroU32,
    },
    Projected {
        bytes: usize,
        window: std::num::NonZeroU32,
    },
    Cache(Vec<Report>),
    Usage {
        summary: String,
        input: Option<u32>,
        window: std::num::NonZeroU32,
        minimum: u32,
        requests: Vec<Report>,
    },
    Reopened,
    PageSize,
    Index(Vec<Session>),
    Page {
        id: String,
        turn: Option<usize>,
        number: NonZeroI64,
        pages: usize,
        entries: Vec<Entry>,
    },
    Refresh {
        input: Option<u32>,
        minimum: u32,
    },
}
#[derive(Serialize, Deserialize)]
pub enum Decision {
    Skip,
    Text(String),
    Projection(String, BTreeSet<String>),
    Step(Step),
    Sizes(NonZeroUsize, NonZeroUsize),
}
#[derive(Serialize, Deserialize)]
pub enum Step {
    Compact,
    Handoff,
    Reset,
    Pick,
    Reference,
    Resume,
    Notice(String),
}
fn natural(n: u64) -> Value {
    let bounded = n.min(i64::MAX as u64) as i64;
    count(bounded)
}
fn threshold(tokens: std::num::NonZeroU32) -> Value {
    let raw = tokens.get();
    count(raw)
}

fn size(n: usize) -> Value {
    natural(n as u64)
}
fn list<T>(items: &[T], f: impl Fn(&T) -> Value) -> Value {
    let values = items.iter().map(f);
    run::list(values, None)
}
fn strings(items: &[String]) -> Value {
    list(items, |s| text(s))
}
fn ids(items: &[u64]) -> Value {
    list(items, |n| {
        let id = n.to_string();
        text(&id)
    })
}
fn reports(items: &[Report]) -> Value {
    list(items, |r| schema::encode(r, REPORT))
}
fn rows<T>(items: &[T], encode: fn(&T) -> Value) -> Value {
    match items {
        [] => variant(0, []),
        [one] => variant(1, [encode(one)]),
        many => {
            let (left, right) = many.split_at(many.len() / 2);
            variant(2, [rows(left, encode), rows(right, encode)])
        }
    }
}
fn event(data: &Event) -> Value {
    match data {
        Event::Instructions => variant(0, []),
        Event::RoleResume { role, id, jobs } => variant(1, [text(role), text(id), ids(jobs)]),
        Event::ResumeSaved {
            id,
            reader,
            workers,
            jobs,
            reference,
            entries,
            older,
            plan,
        } => variant(
            2,
            [
                text(id),
                text(reader),
                list(workers, |w| schema::encode(w, WORKER)),
                ids(jobs),
                Value::Boolean(*reference),
                rows(entries, |e| schema::encode(e, ENTRY_FIELDS)),
                Value::Boolean(*older),
                {
                    let value = plan.as_deref();
                    optional(value, text)
                },
            ],
        ),
        Event::ReferencePrompt { id, message } => variant(3, [text(id), text(message)]),
        Event::Support {
            provider,
            model,
            editing,
        } => variant(4, [text(provider), text(model), Value::Boolean(*editing)]),
        Event::Project {
            session,
            workers,
            jobs,
        } => variant(
            5,
            [
                {
                    let value = session.as_deref();
                    optional(value, text)
                },
                list(workers, |w| schema::encode(w, WORKER)),
                ids(jobs),
            ],
        ),
        Event::Workflow {
            command,
            pending,
            empty,
        } => variant(
            6,
            [
                text(command),
                Value::Boolean(*pending),
                Value::Boolean(*empty),
            ],
        ),
        Event::Answer {
            continuation,
            text: body,
        } => variant(7, [Value::Boolean(*continuation), text(body)]),
        Event::Limit {
            input,
            added,
            window,
        } => variant(8, [count(*input), size(*added), threshold(*window)]),
        Event::Projected { bytes, window } => variant(9, [size(*bytes), threshold(*window)]),
        Event::Cache(rows) => variant(10, [reports(rows)]),
        Event::Usage {
            summary,
            input,
            window,
            minimum,
            requests,
        } => variant(
            11,
            [
                text(summary),
                optional(*input, count),
                threshold(*window),
                count(*minimum),
                reports(requests),
            ],
        ),
        Event::Refresh { input, minimum } => {
            variant(15, [optional(*input, count), count(*minimum)])
        }
        Event::Reopened => variant(16, []),
        Event::PageSize => variant(12, []),
        Event::Index(items) => variant(13, [rows(items, |s| schema::encode(s, SESSION))]),
        Event::Page {
            id,
            turn,
            number,
            pages,
            entries,
        } => variant(
            14,
            [
                text(id),
                optional(*turn, size),
                {
                    let value = number.get();
                    Value::Integer(value)
                },
                size(*pages),
                rows(entries, |e| schema::encode(e, ENTRY_FIELDS)),
            ],
        ),
    }
}

fn positive(n: i64) -> Result<NonZeroUsize, String> {
    let value = usize::try_from(n).map_err(|error| error.to_string())?;
    NonZeroUsize::new(value).ok_or_else(|| format!("Expected a positive page size, got {n}"))
}
fn projection_role(value: &Value) -> Result<String, String> {
    let Value::Text(role) = value else {
        let reason = "Expected a projection role".into();
        return Err(reason);
    };
    match role.as_ref() {
        "user" | "assistant" => {
            let name = role.to_string();
            Ok(name)
        }
        _ => Err(format!(
            "Unknown projection role {role:?}; expected user or assistant"
        )),
    }
}
fn decision(value: Value) -> Result<Decision, String> {
    let Value::Record(r) = value else {
        return {
            let reason = "Expected context decision".into();
            Err(reason)
        };
    };
    let output = match (r.shape.index, r.fields.as_ref()) {
        (0, []) => Decision::Skip,
        (1, [Value::Text(body)]) => {
            let text = body.to_string();
            Decision::Text(text)
        }
        (2, [Value::Text(message), Value::List(roles)]) => {
            let roles = run::items(roles)
                .map(projection_role)
                .collect::<Result<BTreeSet<_>, _>>()?;
            if message.trim().is_empty() || roles.is_empty() {
                return {
                    let reason = "Empty context projection".into();
                    Err(reason)
                };
            }
            let message = message.to_string();
            Decision::Projection(message, roles)
        }
        (3, []) => Decision::Step(Step::Compact),
        (4, []) => Decision::Step(Step::Handoff),
        (5, []) => Decision::Step(Step::Reset),
        (6, []) => Decision::Step(Step::Pick),
        (7, []) => Decision::Step(Step::Reference),
        (8, []) => Decision::Step(Step::Resume),
        (9, [Value::Text(body)]) => {
            let text = body.to_string();
            let step = Step::Notice(text);
            Decision::Step(step)
        }
        (10, [Value::Integer(rows), Value::Integer(bytes)]) => {
            let limit = positive(*rows)?;
            let bytes = positive(*bytes)?;
            Decision::Sizes(limit, bytes)
        }
        _ => {
            return {
                let reason = "Invalid context decision".into();
                Err(reason)
            };
        }
    };
    Ok(output)
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Listing {
    Loading,
    Failed(String),
    Ready,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Heading {
    Context {
        active: usize,
        bytes: usize,
        reference: Option<usize>,
        reopened: bool,
        total: usize,
        notice: String,
        input: Option<u32>,
        window: std::num::NonZeroU32,
    },
    Sessions {
        command: String,
        filter: String,
        shown: usize,
        total: usize,
        listing: Listing,
    },
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Card {
    Turn {
        number: usize,
        bytes: usize,
        included: bool,
        pending: bool,
        selected: bool,
        text: String,
    },
    Saved {
        id: String,
        age: u64,
        damaged: bool,
        selected: bool,
        text: String,
    },
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Overlay {
    pub heading: Heading,
    pub width: usize,
    pub cards: Vec<Card>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Panel {
    pub title: String,
    pub help: String,
    pub empty: String,
    pub spacing: String,
    pub rows: Vec<Vec<Span>>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Span {
    pub style: String,
    pub text: String,
}
fn heading(data: &Heading) -> Value {
    match data {
        Heading::Context {
            active,
            bytes,
            reference,
            reopened,
            total,
            notice,
            input,
            window,
        } => variant(
            0,
            [
                size(*active),
                size(*bytes),
                optional(*reference, size),
                Value::Boolean(*reopened),
                size(*total),
                text(notice),
                optional(*input, count),
                threshold(*window),
            ],
        ),
        Heading::Sessions {
            command,
            filter,
            shown,
            total,
            listing,
        } => {
            let state = match listing {
                Listing::Loading => variant(0, []),
                Listing::Failed(reason) => variant(1, [text(reason)]),
                Listing::Ready => variant(2, []),
            };
            variant(
                1,
                [
                    text(command),
                    text(filter),
                    size(*shown),
                    size(*total),
                    state,
                ],
            )
        }
    }
}
fn card(input: &Card, width: usize) -> Value {
    match input {
        Card::Turn {
            number,
            bytes,
            included,
            pending,
            selected,
            text: body,
        } => variant(
            0,
            [
                size(*number),
                size(*bytes),
                Value::Boolean(*included),
                Value::Boolean(*pending),
                Value::Boolean(*selected),
                size(width),
                text(body),
            ],
        ),
        Card::Saved {
            id,
            age,
            damaged,
            selected,
            text: body,
        } => variant(
            1,
            [
                text(id),
                {
                    let length = id.chars().count();
                    size(length)
                },
                natural(*age),
                Value::Boolean(*damaged),
                Value::Boolean(*selected),
                size(width),
                text(body),
            ],
        ),
    }
}
fn fit(body: &str, width: i64, pad: bool) -> Result<String, String> {
    let width = u16::try_from(width).map_err(|error| error.to_string())?;
    let width = usize::from(width);
    let length = body.chars().count();
    if length > width {
        let keep = width.saturating_sub(1);
        let mut short: String = body.chars().take(keep).collect();
        short.push('…');
        return Ok(short);
    }
    if pad {
        return Ok(format!("{body:width$}"));
    }
    let text = body.to_owned();
    Ok(text)
}
fn span(value: &Value) -> Result<Span, String> {
    let Value::Record(r) = value else {
        return {
            let reason = "Expected span".into();
            Err(reason)
        };
    };
    match r.fields.as_ref() {
        [Value::Text(style), Value::Text(body)] => Ok(Span {
            style: style.to_string(),
            text: body.to_string(),
        }),
        [
            Value::Text(style),
            Value::Text(body),
            Value::Integer(width),
            Value::Boolean(pad),
        ] => Ok(Span {
            style: style.to_string(),
            text: fit(body, *width, *pad)?,
        }),
        _ => {
            let reason = "Invalid span".into();
            Err(reason)
        }
    }
}
fn render(program: &run::Program, modules: &[Module], data: &Overlay) -> Result<Panel, String> {
    let input = heading(&data.heading);
    let cards = data.cards.iter().map(|item| card(item, data.width));
    panel(program, modules, input, cards)
}

pub(super) fn notice(
    program: &run::Program,
    modules: &[Module],
    input: Value,
) -> Result<String, String> {
    let reply = boundary::enter(program, modules, "decide", input)?;
    match decision(reply)? {
        Decision::Text(text) | Decision::Step(Step::Notice(text)) => Ok(text),
        _ => {
            let reason = "A context notice scenario must return text, not an action".into();
            Err(reason)
        }
    }
}

pub(super) fn sample(
    program: &run::Program,
    modules: &[Module],
    input: Value,
) -> Result<Panel, String> {
    let Value::Tuple(pair) = input else {
        let reason = "Expected context snapshot".into();
        return Err(reason);
    };
    let [heading, Value::List(cards)] = pair.as_ref() else {
        let reason = "Expected heading and cards".into();
        return Err(reason);
    };
    let heading = heading.clone();
    let cards = run::items(cards).cloned();
    panel(program, modules, heading, cards)
}

fn panel(
    program: &run::Program,
    modules: &[Module],
    input: Value,
    cards: impl Iterator<Item = Value>,
) -> Result<Panel, String> {
    let Value::Record(r) = boundary::enter(program, modules, "heading", input)? else {
        return {
            let reason = "Expected panel".into();
            Err(reason)
        };
    };
    let [
        Value::Text(title),
        Value::Text(help),
        Value::Text(empty),
        Value::Text(spacing),
    ] = r.fields.as_ref()
    else {
        return {
            let reason = "Invalid panel".into();
            Err(reason)
        };
    };
    let rows = cards
        .map(|input| {
            let Value::List(spans) = boundary::enter(program, modules, "card", input)? else {
                return {
                    let reason = "Expected spans".into();
                    Err(reason)
                };
            };
            run::items(&spans).map(span).collect()
        })
        .collect::<Result<_, String>>()?;
    Ok(Panel {
        title: title.to_string(),
        help: help.to_string(),
        empty: empty.to_string(),
        spacing: spacing.to_string(),
        rows,
    })
}

pub(super) fn answer(
    program: &run::Program,
    modules: &[Module],
    input: Input,
) -> Result<Vec<u8>, rmp_serde::encode::Error> {
    match input {
        Input::Policy(data) => {
            let input = event(&data);
            let value = boundary::enter(program, modules, "decide", input).and_then(decision);
            rmp_serde::to_vec(&value)
        }
        Input::View(data) => {
            let result = render(program, modules, &data);
            rmp_serde::to_vec(&result)
        }
    }
}

pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::record(module, "Worker", WORKER)?;
    schema::record(module, "Request", REPORT)?;
    schema::record(module, "Counts", COUNTS)?;
    schema::record(module, "Occupancy", OCCUPANCY)?;
    schema::record(module, "Entry", ENTRY_FIELDS)?;
    schema::record(module, "Session", SESSION)?;
    schema::variants(
        module,
        "Rows",
        &[
            ("Empty", &[]),
            ("One", &["a"]),
            ("Both", &["Rows(a)", "Rows(a)"]),
        ],
    )?;
    schema::variants(
        module,
        "Change",
        &[
            ("CacheKey", &[]),
            ("History", &[]),
            ("InstructionsChanged", &["List(String)"]),
            ("Model", &["String", "String"]),
            ("Provider", &["String", "String"]),
            ("Reasoning", &["String", "String"]),
            ("Settings", &[]),
            ("Tools", &[]),
        ],
    )?;
    schema::variants(
        module,
        "Speaker",
        &[
            ("User", &[]),
            ("Assistant", &[]),
            ("Call", &["String", "String"]),
            ("ResultOf", &["String", "pank/status.Optional(String)"]),
        ],
    )?;
    schema::variants(
        module,
        "Match",
        &[("Hit", &["Entry"]), ("Headline", &["Int", "String"])],
    )?;
    schema::variants(
        module,
        "Event",
        &[
            ("Instructions", &[]),
            (
                "RoleResume",
                &["role: String", "id: String", "jobs: List(String)"],
            ),
            (
                "ResumeSaved",
                &[
                    "id: String",
                    "reader: String",
                    "workers: List(Worker)",
                    "jobs: List(String)",
                    "reference: Bool",
                    "entries: Rows(Entry)",
                    "older: Bool",
                    "plan: pank/status.Optional(String)",
                ],
            ),
            ("ReferencePrompt", &["id: String", "message: String"]),
            (
                "Support",
                &["provider: String", "model: String", "editing: Bool"],
            ),
            (
                "Project",
                &[
                    "session: pank/status.Optional(String)",
                    "workers: List(Worker)",
                    "jobs: List(String)",
                ],
            ),
            (
                "Workflow",
                &["command: String", "pending: Bool", "empty: Bool"],
            ),
            ("Answer", &["continuation: Bool", "text: String"]),
            ("Limit", &["input: Int", "added: Int", "window: Int"]),
            ("Projected", &["bytes: Int", "window: Int"]),
            ("Cache", &["List(Request)"]),
            (
                "Usage",
                &[
                    "summary: String",
                    "input: pank/status.Optional(Int)",
                    "window: Int",
                    "minimum: Int",
                    "requests: List(Request)",
                ],
            ),
            ("PageSize", &[]),
            ("Index", &["Rows(Session)"]),
            (
                "Page",
                &[
                    "id: String",
                    "turn: pank/status.Optional(Int)",
                    "number: Int",
                    "pages: Int",
                    "entries: Rows(Entry)",
                ],
            ),
            (
                "Refresh",
                &["input: pank/status.Optional(Int)", "minimum: Int"],
            ),
            ("Reopened", &[]),
        ],
    )?;
    schema::variants(
        module,
        "Decision",
        &[
            ("Skip", &[]),
            ("Text", &["String"]),
            ("Projection", &["String", "List(String)"]),
            ("Compact", &[]),
            ("Handoff", &[]),
            ("Reset", &[]),
            ("Pick", &[]),
            ("Reference", &[]),
            ("Resume", &[]),
            ("Notice", &["String"]),
            ("Sizes", &["Int", "Int"]),
        ],
    )?;
    schema::variants(
        module,
        "Listing",
        &[("Loading", &[]), ("Failed", &["String"]), ("Ready", &[])],
    )?;
    schema::variants(
        module,
        "Heading",
        &[
            (
                "Context",
                &[
                    "active: Int",
                    "bytes: Int",
                    "reference: pank/status.Optional(Int)",
                    "reopened: Bool",
                    "total: Int",
                    "notice: String",
                    "input: pank/status.Optional(Int)",
                    "window: Int",
                ],
            ),
            (
                "Sessions",
                &[
                    "command: String",
                    "filter: String",
                    "shown: Int",
                    "total: Int",
                    "listing: Listing",
                ],
            ),
        ],
    )?;
    schema::variants(
        module,
        "Card",
        &[
            (
                "Turn",
                &[
                    "number: Int",
                    "bytes: Int",
                    "included: Bool",
                    "pending: Bool",
                    "selected: Bool",
                    "width: Int",
                    "text: String",
                ],
            ),
            (
                "Saved",
                &[
                    "id: String",
                    "length: Int",
                    "age: Int",
                    "damaged: Bool",
                    "selected: Bool",
                    "width: Int",
                    "text: String",
                ],
            ),
        ],
    )?;
    schema::variants(
        module,
        "Panel",
        &[(
            "Panel",
            &[
                "title: String",
                "help: String",
                "empty: String",
                "spacing: String",
            ],
        )],
    )?;
    schema::variants(
        module,
        "Span",
        &[
            ("Span", &["style: String", "text: String"]),
            (
                "Fit",
                &["style: String", "text: String", "columns: Int", "pad: Bool"],
            ),
        ],
    )?;
    Ok(())
}
