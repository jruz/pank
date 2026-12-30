use super::{Contract, Request, status};
use crate::{
    Module,
    boundary::{self, count, optional, text, variant},
    host,
    run::{self, Value},
    schema::{self, Field},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, marker::PhantomData, num::NonZeroU32};

const SOURCE: &str = include_str!("../../../../extensions/src/pank/chat.gleam");

const VALID_ROLES: &[&str] = &[
    "accent",
    "bold",
    "code",
    "error",
    "italic",
    "muted",
    "number",
    "panel",
    "strike",
    "string",
    "text",
    "underline",
    "warning",
];

const BUDGET_ENTRY: &str = "import context
import pank/list
import pank/status as s
pub fn render(windows: List(s.Optional(Int))) -> List(Int) {
  list.map(windows, context.budget)
}";

const CONVERSATION_ENTRY: &str = "import conversation
import pank/chat as c
import pank/list
fn render_item(item: c.ConversationItem) -> c.RenderedItem {
  case item {
    c.UserMessage(id, blocks) -> c.RenderedUser(id, conversation.markdown(blocks))
    c.AssistantMessage(id, width, blocks, elapsed_minutes) -> {
      let frame = conversation.response(width)
      let content = case frame.highlight {
        True -> conversation.markdown(blocks)
        False -> c.Empty
      }
      c.RenderedAssistant(id, frame, content, conversation.footer(elapsed_minutes))
    }
  }
}
pub fn render(data: c.ConversationSnapshot) -> #(c.ResponseFrame, List(c.RenderedItem)) {
  #(conversation.response(80), list.map(data.items, render_item))
}";

const MESSAGES_ENTRY: &str = "import messages
import pank/chat as c
pub fn render(data: c.MessagesSnapshot) -> List(c.MessageRow) {
  messages.render(data)
}";

const ACTIVITY_ENTRY: &str = "import activityline
import pank/chat as c
pub fn render(data: c.ActivitySnapshot) -> c.ActivityOutput {
  activityline.render(data)
}";

const TOOLS_ENTRY: &str = "import tool_view
import pank/chat as c
pub fn render(data: c.ToolsSnapshot) -> c.ToolsOutput {
  tool_view.render(data)
}";

fn feature_modules(name: &'static str, source: &str, entry: &'static str) -> Vec<Module> {
    vec![
        host::module("pank/facts", host::FACTS),
        host::module("pank/sources", super::sources::SOURCE),
        host::module("pank/status", status::SOURCE),
        super::list_module(),
        host::module("pank/chat", SOURCE),
        host::module(name, source),
        host::module("pank_entry", entry),
    ]
}

pub type BudgetMap = BTreeMap<Option<u32>, NonZeroU32>;

pub const EFFECTIVE_BUDGET: Contract<Vec<Option<u32>>, Option<BudgetMap>> = Contract {
    modules: |source| {
        vec![
            host::module("pank/facts", host::FACTS),
            host::module("pank/sources", super::sources::SOURCE),
            host::module("pank/status", status::SOURCE),
            host::module("pank/context", super::context::TYPES),
            super::list_module(),
            host::module("context", source),
            host::module("pank_entry", BUDGET_ENTRY),
        ]
    },
    request: |windows| {
        let input = Input::Budget(windows);
        let request = Box::new(input);
        Request::Chat(request)
    },
    reply: PhantomData,
};

pub const CONVERSATION: Contract<ConversationSnapshot, Option<ConversationOutput>> = Contract {
    modules: |source| feature_modules("conversation", source, CONVERSATION_ENTRY),
    request: |data| {
        let input = Input::Conversation(data);
        let request = Box::new(input);
        Request::Chat(request)
    },
    reply: PhantomData,
};

pub const MESSAGES: Contract<MessagesSnapshot, Option<Vec<MessageRow>>> = Contract {
    modules: |source| feature_modules("messages", source, MESSAGES_ENTRY),
    request: |data| {
        let input = Input::Messages(data);
        let request = Box::new(input);
        Request::Chat(request)
    },
    reply: PhantomData,
};

pub const ACTIVITY: Contract<ActivitySnapshot, Option<ActivityOutput>> = Contract {
    modules: |source| feature_modules("activityline", source, ACTIVITY_ENTRY),
    request: |data| {
        let data = Box::new(data);
        let input = Input::Activity(data);
        let request = Box::new(input);
        Request::Chat(request)
    },
    reply: PhantomData,
};

pub const TOOLS: Contract<ToolsSnapshot, Option<ToolsOutput>> = Contract {
    modules: |source| feature_modules("tool_view", source, TOOLS_ENTRY),
    request: |data| {
        let input = Input::Tools(data);
        let request = Box::new(input);
        Request::Chat(request)
    },
    reply: PhantomData,
};

#[derive(Serialize, Deserialize)]
pub(crate) enum Input {
    Activity(Box<ActivitySnapshot>),
    Budget(Vec<Option<u32>>),
    Conversation(ConversationSnapshot),
    Messages(MessagesSnapshot),
    Tools(ToolsSnapshot),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Node {
    Empty,
    Text(String),
    Row(Vec<Node>),
    Column(Vec<Node>),
    Target {
        name: String,
        child: Box<Node>,
    },
    Style {
        role: String,
        child: Box<Node>,
    },
    Highlight {
        language: String,
        code: String,
    },
    Hyperlink {
        url: String,
        child: Box<Node>,
    },
    Fill(Box<Node>),
    Fit {
        marker: String,
        child: Box<Node>,
    },
    Grid {
        minimum: usize,
        bar: String,
        rule: String,
        cross: String,
        end: String,
        rows: Vec<Vec<Node>>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Inline {
    Plain(String),
    Bold(Vec<Inline>),
    Italic(Vec<Inline>),
    Strike(String),
    InlineCode(String),
    Url(String),
    Link { label: String, url: String },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum MarkdownBlock {
    Heading {
        level: usize,
        content: Vec<Inline>,
    },
    Item {
        indent: String,
        content: Vec<Inline>,
    },
    Quote(Vec<Inline>),
    CodeOpen(String),
    CodeLine {
        language: String,
        code: String,
    },
    CodeClose,
    Table(Vec<Vec<Vec<Inline>>>),
    Paragraph(Vec<Inline>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ResponseFrame {
    pub panel: bool,
    pub horizontal: u16,
    pub vertical: u16,
    pub highlight: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum ConversationItem {
    User {
        id: usize,
        blocks: Vec<MarkdownBlock>,
    },
    Assistant {
        id: usize,
        width: u16,
        blocks: Vec<MarkdownBlock>,
        elapsed_minutes: Option<u64>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ConversationSnapshot {
    pub items: Vec<ConversationItem>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum RenderedItem {
    User {
        id: usize,
        content: Node,
    },
    Assistant {
        id: usize,
        frame: ResponseFrame,
        content: Node,
        footer: Node,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ConversationOutput {
    pub probe: ResponseFrame,
    pub items: Vec<RenderedItem>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CacheWindow {
    pub provider: String,
    pub cached: bool,
    pub lifetime: u64,
    pub sent: u64,
    pub now: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct MessagesSnapshot {
    pub feedback: Vec<String>,
    pub hints: Vec<String>,
    pub copied: Vec<String>,
    pub errors: Vec<String>,
    pub cache: Option<CacheWindow>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct MessageRow {
    pub target: String,
    pub text: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Moment {
    pub date: String,
    pub day: String,
    pub month: String,
    pub time: String,
    pub weekday: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Pause {
    pub agent: Option<String>,
    pub provider: String,
    pub now: Moment,
    pub until: Moment,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Retry {
    pub agent: Option<String>,
    pub attempt: u32,
    pub limit: u32,
    pub seconds: u64,
    pub status: Option<u16>,
    pub failure: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum SessionActivity {
    Idle,
    Streaming {
        reasoning: bool,
        frame: Option<usize>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Snippet {
    SingleLine(String),
    MultiLine { first: String, full: String },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum LaunchCommand {
    Tool { tool: String, query: Snippet },
    Bash(Snippet),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ShellOutput {
    pub status: Option<String>,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum DelegationKind {
    Spawn,
    List,
    Steer,
    Terminate,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum EditLine {
    Created(String),
    Deleted(String),
    Updated(String),
    Moved(String, String),
    Added(usize, String),
    Removed(usize, String),
    Truncated,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum CallDetail {
    Delegation {
        kind: DelegationKind,
        role: Option<String>,
        phase: Option<String>,
        cwd: Option<String>,
        id: Option<String>,
        message: Option<Snippet>,
        raw: Snippet,
    },
    Launch(Vec<LaunchCommand>),
    BashCommand {
        command: Snippet,
        shell: Option<ShellOutput>,
    },
    Script {
        source: Snippet,
        paths: Vec<Snippet>,
    },
    Edits {
        summary: Snippet,
        lines: Vec<EditLine>,
    },
    Generic(Snippet),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum SettledOutcome {
    Success,
    Error,
    Rejected(String),
    LaunchFailed(String),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum LiveOperation {
    Running(u64),
    Settled {
        elapsed_ms: u64,
        outcome: SettledOutcome,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct RestoredOperation {
    pub elapsed_ms: u64,
    pub outcome: SettledOutcome,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum LiveCallState {
    Running(u64),
    Succeeded { elapsed_ms: u64, output: Snippet },
    Failed { elapsed_ms: u64, output: Snippet },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum RestoredCallState {
    Missing,
    Unreported {
        elapsed_ms: Option<u64>,
        output: Snippet,
    },
    Succeeded {
        elapsed_ms: Option<u64>,
        output: Snippet,
    },
    Failed {
        elapsed_ms: Option<u64>,
        output: Snippet,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum CallStatus {
    Live {
        state: LiveCallState,
        operations: Vec<(usize, LiveOperation)>,
    },
    Restored {
        state: RestoredCallState,
        operations: Vec<(usize, RestoredOperation)>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LiveCall {
    pub agent: Option<String>,
    pub label: String,
    pub detail: CallDetail,
    pub state: LiveCallState,
    pub operations: Vec<(usize, LiveOperation)>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ActivitySnapshot {
    pub session: SessionActivity,
    pub pauses: Vec<Pause>,
    pub retries: Vec<Retry>,
    pub call: Option<LiveCall>,
    pub width: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ActivityOutput {
    pub linger_seconds: u64,
    pub rows: Vec<Node>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum WorkerState {
    Running,
    Settling,
    Ready,
    Failed,
    SaveFailed,
    Closed,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct WorkerSettlement {
    pub error: Option<String>,
    pub save_error: Option<String>,
    pub cleanup_error: Option<String>,
    pub rejected: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct WorkerCard {
    pub id: String,
    pub session: Option<String>,
    pub cwd: Option<String>,
    pub role: String,
    pub model: String,
    pub state: WorkerState,
    pub message: String,
    pub output: String,
    pub tokens: Option<u32>,
    pub budget: NonZeroU32,
    pub settlement: Option<WorkerSettlement>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum ToolCardItem {
    Notice(String),
    Call {
        label: String,
        detail: Box<CallDetail>,
        status: CallStatus,
    },
    Worker(Box<WorkerCard>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum ToolMode {
    Main,
    Subagents,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ToolsSnapshot {
    pub mode: ToolMode,
    pub expanded: bool,
    pub width: usize,
    pub items: Vec<ToolCardItem>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ToolPanel {
    pub title: String,
    pub help: String,
    pub empty: String,
    pub horizontal: u16,
    pub vertical: u16,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ToolsOutput {
    pub panel: ToolPanel,
    pub cards: Vec<Node>,
}

fn natural(value: u64) -> Value {
    let maximum = i64::MAX.cast_unsigned();
    let bounded = value.min(maximum).cast_signed();
    Value::Integer(bounded)
}
fn size_val(value: usize) -> Value {
    let size = value as u64;
    natural(size)
}
fn list_val<T>(items: &[T], encode: impl Fn(&T) -> Value) -> Value {
    let encoded = items.iter().map(encode);
    run::list(encoded, None)
}

fn optional_ref<T>(value: &Option<T>, encode: impl FnOnce(&T) -> Value) -> Value {
    let value = value.as_ref();
    optional(value, encode)
}
fn optional_text(value: &Option<String>) -> Value {
    let value = value.as_deref();
    optional(value, text)
}
fn strings(items: &[String]) -> Value {
    list_val(items, |item| text(item))
}

fn encode_inline(node: &Inline) -> Value {
    match node {
        Inline::Plain(value) => variant(0, [text(value)]),
        Inline::Bold(children) => variant(1, [list_val(children, encode_inline)]),
        Inline::Italic(children) => variant(2, [list_val(children, encode_inline)]),
        Inline::Strike(value) => variant(3, [text(value)]),
        Inline::InlineCode(value) => variant(4, [text(value)]),
        Inline::Url(value) => variant(5, [text(value)]),
        Inline::Link { label, url } => variant(6, [text(label), text(url)]),
    }
}

fn encode_block(block: &MarkdownBlock) -> Value {
    match block {
        MarkdownBlock::Heading { level, content } => {
            variant(0, [size_val(*level), list_val(content, encode_inline)])
        }
        MarkdownBlock::Item { indent, content } => {
            variant(1, [text(indent), list_val(content, encode_inline)])
        }
        MarkdownBlock::Quote(content) => variant(2, [list_val(content, encode_inline)]),
        MarkdownBlock::CodeOpen(language) => variant(3, [text(language)]),
        MarkdownBlock::CodeLine { language, code } => variant(4, [text(language), text(code)]),
        MarkdownBlock::CodeClose => variant(5, []),
        MarkdownBlock::Table(rows) => variant(
            6,
            [list_val(rows, |row| {
                list_val(row, |cell| list_val(cell, encode_inline))
            })],
        ),
        MarkdownBlock::Paragraph(content) => variant(7, [list_val(content, encode_inline)]),
    }
}

fn encode_conversation_item(item: &ConversationItem) -> Value {
    match item {
        ConversationItem::User { id, blocks } => {
            variant(0, [size_val(*id), list_val(blocks, encode_block)])
        }
        ConversationItem::Assistant {
            id,
            width,
            blocks,
            elapsed_minutes,
        } => variant(
            1,
            [
                size_val(*id),
                count(*width),
                list_val(blocks, encode_block),
                optional(*elapsed_minutes, natural),
            ],
        ),
    }
}

const CONVERSATION_SNAPSHOT: [Field<ConversationSnapshot>; 1] = [(
    "items: List(ConversationItem)",
    |s: &ConversationSnapshot| list_val(&s.items, encode_conversation_item),
)];

const CACHE_WINDOW: [Field<CacheWindow>; 5] = [
    ("provider: String", |w| text(&w.provider)),
    ("cached: Bool", |w| Value::Boolean(w.cached)),
    ("lifetime: Int", |w| natural(w.lifetime)),
    ("sent: Int", |w| natural(w.sent)),
    ("now: Int", |w| natural(w.now)),
];

const MESSAGES_SNAPSHOT: [Field<MessagesSnapshot>; 5] = [
    ("feedback: List(String)", |m| strings(&m.feedback)),
    ("hints: List(String)", |m| strings(&m.hints)),
    ("copied: List(String)", |m| strings(&m.copied)),
    ("errors: List(String)", |m| strings(&m.errors)),
    ("cache: pank/status.Optional(CacheWindow)", |m| {
        optional_ref(&m.cache, |w| schema::encode(w, CACHE_WINDOW))
    }),
];

const MOMENT: [Field<Moment>; 5] = [
    ("date: String", |m| text(&m.date)),
    ("day: String", |m| text(&m.day)),
    ("month: String", |m| text(&m.month)),
    ("time: String", |m| text(&m.time)),
    ("weekday: String", |m| text(&m.weekday)),
];

const PAUSE: [Field<Pause>; 4] = [
    ("agent: pank/status.Optional(String)", |p| {
        optional_text(&p.agent)
    }),
    ("provider: String", |p| text(&p.provider)),
    ("now: Moment", |p| schema::encode(&p.now, MOMENT)),
    ("until: Moment", |p| schema::encode(&p.until, MOMENT)),
];

const RETRY: [Field<Retry>; 6] = [
    ("agent: pank/status.Optional(String)", |r| {
        optional_text(&r.agent)
    }),
    ("attempt: Int", |r| count(r.attempt)),
    ("limit: Int", |r| count(r.limit)),
    ("seconds: Int", |r| natural(r.seconds)),
    ("status: pank/status.Optional(Int)", |r| {
        optional(r.status, count)
    }),
    ("failure: String", |r| text(&r.failure)),
];

fn encode_session_activity(session: SessionActivity) -> Value {
    match session {
        SessionActivity::Idle => variant(0, []),
        SessionActivity::Streaming { reasoning, frame } => {
            variant(1, [Value::Boolean(reasoning), optional(frame, size_val)])
        }
    }
}

fn encode_snippet(snippet: &Snippet) -> Value {
    match snippet {
        Snippet::SingleLine(line) => variant(0, [text(line)]),
        Snippet::MultiLine { first, full } => variant(1, [text(first), text(full)]),
    }
}

fn encode_launch_command(command: &LaunchCommand) -> Value {
    match command {
        LaunchCommand::Tool { tool, query } => variant(0, [text(tool), encode_snippet(query)]),
        LaunchCommand::Bash(cmd) => variant(1, [encode_snippet(cmd)]),
    }
}

const SHELL_OUTPUT: [Field<ShellOutput>; 3] = [
    ("status: pank/status.Optional(String)", |s| {
        optional_text(&s.status)
    }),
    ("stdout: String", |s| text(&s.stdout)),
    ("stderr: String", |s| text(&s.stderr)),
];

fn encode_delegation_kind(kind: DelegationKind) -> Value {
    match kind {
        DelegationKind::Spawn => variant(0, []),
        DelegationKind::List => variant(1, []),
        DelegationKind::Steer => variant(2, []),
        DelegationKind::Terminate => variant(3, []),
    }
}

fn encode_edit_line(line: &EditLine) -> Value {
    match line {
        EditLine::Created(path) => variant(0, [text(path)]),
        EditLine::Deleted(path) => variant(1, [text(path)]),
        EditLine::Updated(path) => variant(2, [text(path)]),
        EditLine::Moved(from, to) => variant(3, [text(from), text(to)]),
        EditLine::Added(n, value) => variant(4, [size_val(*n), text(value)]),
        EditLine::Removed(n, value) => variant(5, [size_val(*n), text(value)]),
        EditLine::Truncated => variant(6, []),
    }
}

fn encode_call_detail(detail: &CallDetail) -> Value {
    match detail {
        CallDetail::Delegation {
            kind,
            role,
            phase,
            cwd,
            id,
            message,
            raw,
        } => variant(
            0,
            [
                encode_delegation_kind(*kind),
                optional_text(role),
                optional_text(phase),
                optional_text(cwd),
                optional_text(id),
                optional_ref(message, encode_snippet),
                encode_snippet(raw),
            ],
        ),
        CallDetail::Launch(commands) => variant(1, [list_val(commands, encode_launch_command)]),
        CallDetail::BashCommand { command, shell } => variant(
            2,
            [
                encode_snippet(command),
                optional_ref(shell, |s| schema::encode(s, SHELL_OUTPUT)),
            ],
        ),
        CallDetail::Script { source, paths } => {
            variant(3, [encode_snippet(source), list_val(paths, encode_snippet)])
        }
        CallDetail::Edits { summary, lines } => variant(
            4,
            [encode_snippet(summary), list_val(lines, encode_edit_line)],
        ),
        CallDetail::Generic(summary) => variant(5, [encode_snippet(summary)]),
    }
}

fn encode_settled_outcome(outcome: &SettledOutcome) -> Value {
    match outcome {
        SettledOutcome::Success => variant(0, []),
        SettledOutcome::Error => variant(1, []),
        SettledOutcome::Rejected(reason) => variant(2, [text(reason)]),
        SettledOutcome::LaunchFailed(reason) => variant(3, [text(reason)]),
    }
}

fn encode_live_op(op: &LiveOperation) -> Value {
    match op {
        LiveOperation::Running(ms) => variant(0, [natural(*ms)]),
        LiveOperation::Settled {
            elapsed_ms,
            outcome,
        } => variant(1, [natural(*elapsed_ms), encode_settled_outcome(outcome)]),
    }
}

fn encode_restored_op(op: &RestoredOperation) -> Value {
    variant(
        0,
        [natural(op.elapsed_ms), encode_settled_outcome(&op.outcome)],
    )
}

fn encode_indexed_live((index, op): &(usize, LiveOperation)) -> Value {
    variant(0, [size_val(*index), encode_live_op(op)])
}

fn encode_indexed_restored((index, op): &(usize, RestoredOperation)) -> Value {
    variant(0, [size_val(*index), encode_restored_op(op)])
}

fn encode_live_call_state(state: &LiveCallState) -> Value {
    match state {
        LiveCallState::Running(ms) => variant(0, [natural(*ms)]),
        LiveCallState::Succeeded { elapsed_ms, output } => {
            variant(1, [natural(*elapsed_ms), encode_snippet(output)])
        }
        LiveCallState::Failed { elapsed_ms, output } => {
            variant(2, [natural(*elapsed_ms), encode_snippet(output)])
        }
    }
}

fn encode_restored_call_state(state: &RestoredCallState) -> Value {
    match state {
        RestoredCallState::Missing => variant(0, []),
        RestoredCallState::Unreported { elapsed_ms, output } => {
            variant(1, [optional(*elapsed_ms, natural), encode_snippet(output)])
        }
        RestoredCallState::Succeeded { elapsed_ms, output } => {
            variant(2, [optional(*elapsed_ms, natural), encode_snippet(output)])
        }
        RestoredCallState::Failed { elapsed_ms, output } => {
            variant(3, [optional(*elapsed_ms, natural), encode_snippet(output)])
        }
    }
}

fn encode_call_status(status: &CallStatus) -> Value {
    match status {
        CallStatus::Live { state, operations } => variant(
            0,
            [
                encode_live_call_state(state),
                list_val(operations, encode_indexed_live),
            ],
        ),
        CallStatus::Restored { state, operations } => variant(
            1,
            [
                encode_restored_call_state(state),
                list_val(operations, encode_indexed_restored),
            ],
        ),
    }
}

const LIVE_CALL: [Field<LiveCall>; 5] = [
    ("agent: pank/status.Optional(String)", |c| {
        optional_text(&c.agent)
    }),
    ("label: String", |c| text(&c.label)),
    ("detail: CallDetail", |c| encode_call_detail(&c.detail)),
    ("state: LiveCallState", |c| encode_live_call_state(&c.state)),
    ("operations: List(IndexedLiveOp)", |c| {
        list_val(&c.operations, encode_indexed_live)
    }),
];

const ACTIVITY_SNAPSHOT: [Field<ActivitySnapshot>; 5] = [
    ("session: SessionActivity", |a| {
        encode_session_activity(a.session)
    }),
    ("pauses: List(Pause)", |a| {
        list_val(&a.pauses, |p| schema::encode(p, PAUSE))
    }),
    ("retries: List(Retry)", |a| {
        list_val(&a.retries, |r| schema::encode(r, RETRY))
    }),
    ("call: pank/status.Optional(LiveCall)", |a| {
        optional_ref(&a.call, |c| schema::encode(c, LIVE_CALL))
    }),
    ("width: Int", |a| size_val(a.width)),
];

fn encode_worker_state(state: WorkerState) -> Value {
    match state {
        WorkerState::Running => variant(0, []),
        WorkerState::Settling => variant(1, []),
        WorkerState::Ready => variant(2, []),
        WorkerState::Failed => variant(3, []),
        WorkerState::SaveFailed => variant(4, []),
        WorkerState::Closed => variant(5, []),
    }
}

const WORKER_SETTLEMENT: [Field<WorkerSettlement>; 4] = [
    ("error: pank/status.Optional(String)", |s| {
        optional_text(&s.error)
    }),
    ("save_error: pank/status.Optional(String)", |s| {
        optional_text(&s.save_error)
    }),
    ("cleanup_error: pank/status.Optional(String)", |s| {
        optional_text(&s.cleanup_error)
    }),
    ("rejected: List(String)", |s| strings(&s.rejected)),
];

const WORKER_CARD: [Field<WorkerCard>; 11] = [
    ("id: String", |w| text(&w.id)),
    ("session: pank/status.Optional(String)", |w| {
        optional_text(&w.session)
    }),
    ("cwd: pank/status.Optional(String)", |w| {
        optional_text(&w.cwd)
    }),
    ("role: String", |w| text(&w.role)),
    ("model: String", |w| text(&w.model)),
    ("state: WorkerState", |w| encode_worker_state(w.state)),
    ("message: String", |w| text(&w.message)),
    ("output: String", |w| text(&w.output)),
    ("tokens: pank/status.Optional(Int)", |w| {
        optional(w.tokens, count)
    }),
    ("budget: Int", |w| {
        let budget = w.budget.get();
        count(budget)
    }),
    ("settlement: pank/status.Optional(WorkerSettlement)", |w| {
        optional_ref(&w.settlement, |s| schema::encode(s, WORKER_SETTLEMENT))
    }),
];

fn encode_tool_card_item(item: &ToolCardItem) -> Value {
    match item {
        ToolCardItem::Notice(value) => variant(0, [text(value)]),
        ToolCardItem::Call {
            label,
            detail,
            status,
        } => variant(
            1,
            [
                text(label),
                encode_call_detail(detail),
                encode_call_status(status),
            ],
        ),
        ToolCardItem::Worker(worker) => variant(2, [schema::encode(&**worker, WORKER_CARD)]),
    }
}

fn encode_tool_mode(mode: ToolMode) -> Value {
    match mode {
        ToolMode::Main => variant(0, []),
        ToolMode::Subagents => variant(1, []),
    }
}

const TOOLS_SNAPSHOT: [Field<ToolsSnapshot>; 4] = [
    ("mode: ToolMode", |t| encode_tool_mode(t.mode)),
    ("expanded: Bool", |t| Value::Boolean(t.expanded)),
    ("width: Int", |t| size_val(t.width)),
    ("items: List(ToolCardItem)", |t| {
        list_val(&t.items, encode_tool_card_item)
    }),
];

fn decode_text(value: &Value, name: &str) -> Result<String, String> {
    let Value::Text(text) = value else {
        return Err(format!("Expected String for {name}"));
    };
    let text = text.to_string();
    Ok(text)
}

fn decode_u16(value: &Value, name: &str) -> Result<u16, String> {
    let Value::Integer(number) = value else {
        return Err(format!("Expected Int for {name}"));
    };
    u16::try_from(*number).map_err(|error| format!("Invalid {name}: {number}: {error}"))
}

fn decode_u64(value: &Value, name: &str) -> Result<u64, String> {
    let Value::Integer(number) = value else {
        return Err(format!("Expected Int for {name}"));
    };
    u64::try_from(*number).map_err(|error| format!("Invalid {name}: {number}: {error}"))
}

fn decode_usize(value: &Value, name: &str) -> Result<usize, String> {
    let Value::Integer(number) = value else {
        return Err(format!("Expected Int for {name}"));
    };
    usize::try_from(*number).map_err(|error| format!("Invalid {name}: {number}: {error}"))
}

fn decode_bool(value: &Value, name: &str) -> Result<bool, String> {
    let Value::Boolean(flag) = value else {
        return Err(format!("Expected Bool for {name}"));
    };
    Ok(*flag)
}

fn decode_node(value: &Value) -> Result<Node, String> {
    let Value::Record(record) = value else {
        let error = "Expected a chat Node".to_owned();
        return Err(error);
    };
    match (record.shape.index, record.fields.as_ref()) {
        (0, []) => Ok(Node::Empty),
        (1, [content]) => decode_text(content, "Text").map(Node::Text),
        (2, [Value::List(items)]) => {
            let children = run::items(items)
                .map(decode_node)
                .collect::<Result<_, _>>()?;
            let node = Node::Row(children);
            Ok(node)
        }
        (3, [Value::List(items)]) => {
            let children = run::items(items)
                .map(decode_node)
                .collect::<Result<_, _>>()?;
            let node = Node::Column(children);
            Ok(node)
        }
        (4, [name, child]) => Ok(Node::Target {
            name: decode_text(name, "Target.name")?,
            child: decode_node(child).map(Box::new)?,
        }),
        (5, [role, child]) => {
            let role = decode_text(role, "Style.role")?;
            let name = role.as_str();
            if !VALID_ROLES.contains(&name) {
                return Err(format!("Unknown style role: {role}"));
            }
            Ok(Node::Style {
                role,
                child: decode_node(child).map(Box::new)?,
            })
        }
        (6, [language, code]) => Ok(Node::Highlight {
            language: decode_text(language, "Highlight.language")?,
            code: decode_text(code, "Highlight.code")?,
        }),
        (7, [url, child]) => Ok(Node::Hyperlink {
            url: decode_text(url, "Hyperlink.url")?,
            child: decode_node(child).map(Box::new)?,
        }),
        (8, [child]) => decode_node(child).map(Box::new).map(Node::Fill),
        (9, [marker, child]) => Ok(Node::Fit {
            marker: decode_text(marker, "Fit.marker")?,
            child: decode_node(child).map(Box::new)?,
        }),
        (10, [minimum, bar, rule, cross, end, Value::List(rows)]) => {
            let decoded_rows = run::items(rows)
                .map(|row| {
                    let Value::List(cells) = row else {
                        let error = "Expected Grid row list".to_owned();
                        return Err(error);
                    };
                    run::items(cells).map(decode_node).collect()
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Node::Grid {
                minimum: decode_usize(minimum, "Grid.minimum")?,
                bar: decode_text(bar, "Grid.bar")?,
                rule: decode_text(rule, "Grid.rule")?,
                cross: decode_text(cross, "Grid.cross")?,
                end: decode_text(end, "Grid.end")?,
                rows: decoded_rows,
            })
        }
        _ => {
            let error = "Invalid chat Node".to_owned();
            Err(error)
        }
    }
}

fn decode_response_frame(value: &Value) -> Result<ResponseFrame, String> {
    let Value::Record(record) = value else {
        let error = "Expected ResponseFrame".to_owned();
        return Err(error);
    };
    let [panel, horizontal, vertical, highlight] = record.fields.as_ref() else {
        let error = "Invalid ResponseFrame".to_owned();
        return Err(error);
    };
    Ok(ResponseFrame {
        panel: decode_bool(panel, "ResponseFrame.panel")?,
        horizontal: decode_u16(horizontal, "ResponseFrame.horizontal")?,
        vertical: decode_u16(vertical, "ResponseFrame.vertical")?,
        highlight: decode_bool(highlight, "ResponseFrame.highlight")?,
    })
}

fn decode_rendered_item(value: &Value) -> Result<RenderedItem, String> {
    let Value::Record(record) = value else {
        let error = "Expected RenderedItem".to_owned();
        return Err(error);
    };
    match (record.shape.index, record.fields.as_ref()) {
        (0, [id, content]) => Ok(RenderedItem::User {
            id: decode_usize(id, "RenderedUser.id")?,
            content: decode_node(content)?,
        }),
        (1, [id, frame, content, footer]) => Ok(RenderedItem::Assistant {
            id: decode_usize(id, "RenderedAssistant.id")?,
            frame: decode_response_frame(frame)?,
            content: decode_node(content)?,
            footer: decode_node(footer)?,
        }),
        _ => {
            let error = "Invalid RenderedItem".to_owned();
            Err(error)
        }
    }
}

fn decode_message_row(value: &Value) -> Result<MessageRow, String> {
    let Value::Record(record) = value else {
        let error = "Expected MessageRow".to_owned();
        return Err(error);
    };
    let [target, content] = record.fields.as_ref() else {
        let error = "Invalid MessageRow".to_owned();
        return Err(error);
    };
    Ok(MessageRow {
        target: decode_text(target, "MessageRow.target")?,
        text: decode_text(content, "MessageRow.text")?,
    })
}

fn decode_tool_panel(value: &Value) -> Result<ToolPanel, String> {
    let Value::Record(record) = value else {
        let error = "Expected ToolPanel".to_owned();
        return Err(error);
    };
    let [title, help, empty, horizontal, vertical] = record.fields.as_ref() else {
        let error = "Invalid ToolPanel".to_owned();
        return Err(error);
    };
    Ok(ToolPanel {
        title: decode_text(title, "ToolPanel.title")?,
        help: decode_text(help, "ToolPanel.help")?,
        empty: decode_text(empty, "ToolPanel.empty")?,
        horizontal: decode_u16(horizontal, "ToolPanel.horizontal")?,
        vertical: decode_u16(vertical, "ToolPanel.vertical")?,
    })
}

fn render_budget(
    program: &run::Program,
    modules: &[Module],
    windows: &[Option<u32>],
) -> Result<BTreeMap<Option<u32>, NonZeroU32>, String> {
    let input = list_val(windows, |w| optional(*w, count));
    let Value::List(items) = boundary::enter(program, modules, "render", input)? else {
        let error = "Expected budget list".to_owned();
        return Err(error);
    };
    let values: Vec<NonZeroU32> = run::items(&items)
        .map(|item| {
            let Value::Integer(number) = item else {
                let error = "Expected Int budget".to_owned();
                return Err(error);
            };
            let raw = u32::try_from(*number)
                .map_err(|error| format!("Invalid budget: {number}: {error}"))?;
            NonZeroU32::new(raw).ok_or_else(|| "Budget must be positive".to_owned())
        })
        .collect::<Result<_, _>>()?;
    if values.len() != windows.len() {
        let error = "Budget count mismatch".to_owned();
        return Err(error);
    }
    let budgets = windows.iter().copied().zip(values).collect();
    Ok(budgets)
}

fn render_conversation(
    program: &run::Program,
    modules: &[Module],
    snapshot: &ConversationSnapshot,
) -> Result<ConversationOutput, String> {
    let input = schema::encode(snapshot, CONVERSATION_SNAPSHOT);
    let Value::Tuple(pair) = boundary::enter(program, modules, "render", input)? else {
        let error = "Expected conversation tuple".to_owned();
        return Err(error);
    };
    let [probe, Value::List(items)] = pair.as_ref() else {
        let error = "Invalid conversation output".to_owned();
        return Err(error);
    };
    Ok(ConversationOutput {
        probe: decode_response_frame(probe)?,
        items: run::items(items)
            .map(decode_rendered_item)
            .collect::<Result<_, _>>()?,
    })
}

fn render_messages(
    program: &run::Program,
    modules: &[Module],
    snapshot: &MessagesSnapshot,
) -> Result<Vec<MessageRow>, String> {
    let input = schema::encode(snapshot, MESSAGES_SNAPSHOT);
    let Value::List(items) = boundary::enter(program, modules, "render", input)? else {
        let error = "Expected message rows".to_owned();
        return Err(error);
    };
    run::items(&items).map(decode_message_row).collect()
}

fn render_activity(
    program: &run::Program,
    modules: &[Module],
    snapshot: &ActivitySnapshot,
) -> Result<ActivityOutput, String> {
    let input = schema::encode(snapshot, ACTIVITY_SNAPSHOT);
    let Value::Record(record) = boundary::enter(program, modules, "render", input)? else {
        let error = "Expected ActivityOutput".to_owned();
        return Err(error);
    };
    let [linger, Value::List(rows)] = record.fields.as_ref() else {
        let error = "Invalid ActivityOutput".to_owned();
        return Err(error);
    };
    Ok(ActivityOutput {
        linger_seconds: decode_u64(linger, "ActivityOutput.linger_seconds")?,
        rows: run::items(rows)
            .map(decode_node)
            .collect::<Result<_, _>>()?,
    })
}

fn render_tools(
    program: &run::Program,
    modules: &[Module],
    snapshot: &ToolsSnapshot,
) -> Result<ToolsOutput, String> {
    let input = schema::encode(snapshot, TOOLS_SNAPSHOT);
    let Value::Record(record) = boundary::enter(program, modules, "render", input)? else {
        let error = "Expected ToolsOutput".to_owned();
        return Err(error);
    };
    let [panel, Value::List(cards)] = record.fields.as_ref() else {
        let error = "Invalid ToolsOutput".to_owned();
        return Err(error);
    };
    Ok(ToolsOutput {
        panel: decode_tool_panel(panel)?,
        cards: run::items(cards)
            .map(decode_node)
            .collect::<Result<_, _>>()?,
    })
}

pub(super) fn answer(
    program: &run::Program,
    modules: &[Module],
    input: Input,
) -> Result<Vec<u8>, rmp_serde::encode::Error> {
    match input {
        Input::Budget(windows) => {
            let result = render_budget(program, modules, &windows);
            rmp_serde::to_vec(&result)
        }
        Input::Conversation(snapshot) => {
            let result = render_conversation(program, modules, &snapshot);
            rmp_serde::to_vec(&result)
        }
        Input::Messages(snapshot) => {
            let result = render_messages(program, modules, &snapshot);
            rmp_serde::to_vec(&result)
        }
        Input::Activity(snapshot) => {
            let result = render_activity(program, modules, &snapshot);
            rmp_serde::to_vec(&result)
        }
        Input::Tools(snapshot) => {
            let result = render_tools(program, modules, &snapshot);
            rmp_serde::to_vec(&result)
        }
    }
}

pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::variants(
        module,
        "Node",
        &[
            ("Empty", &[]),
            ("Text", &["String"]),
            ("Row", &["List(Node)"]),
            ("Column", &["List(Node)"]),
            ("Target", &["name: String", "child: Node"]),
            ("Style", &["role: String", "child: Node"]),
            ("Highlight", &["language: String", "code: String"]),
            ("Hyperlink", &["url: String", "child: Node"]),
            ("Fill", &["child: Node"]),
            ("Fit", &["marker: String", "child: Node"]),
            (
                "Grid",
                &[
                    "minimum: Int",
                    "bar: String",
                    "rule: String",
                    "cross: String",
                    "end: String",
                    "rows: List(List(Node))",
                ],
            ),
        ],
    )?;
    schema::variants(
        module,
        "Inline",
        &[
            ("Plain", &["String"]),
            ("Bold", &["List(Inline)"]),
            ("Italic", &["List(Inline)"]),
            ("Strike", &["String"]),
            ("InlineCode", &["String"]),
            ("Url", &["String"]),
            ("Link", &["label: String", "url: String"]),
        ],
    )?;
    schema::variants(
        module,
        "MarkdownBlock",
        &[
            ("Heading", &["level: Int", "content: List(Inline)"]),
            ("Item", &["indent: String", "content: List(Inline)"]),
            ("Quote", &["content: List(Inline)"]),
            ("CodeOpen", &["language: String"]),
            ("CodeLine", &["language: String", "code: String"]),
            ("CodeClose", &[]),
            ("Table", &["rows: List(List(List(Inline)))"]),
            ("Paragraph", &["content: List(Inline)"]),
        ],
    )?;
    schema::variants(
        module,
        "ResponseFrame",
        &[(
            "ResponseFrame",
            &[
                "panel: Bool",
                "horizontal: Int",
                "vertical: Int",
                "highlight: Bool",
            ],
        )],
    )?;
    schema::variants(
        module,
        "ConversationItem",
        &[
            ("UserMessage", &["id: Int", "blocks: List(MarkdownBlock)"]),
            (
                "AssistantMessage",
                &[
                    "id: Int",
                    "width: Int",
                    "blocks: List(MarkdownBlock)",
                    "elapsed_minutes: pank/status.Optional(Int)",
                ],
            ),
        ],
    )?;
    schema::record(module, "ConversationSnapshot", CONVERSATION_SNAPSHOT)?;
    schema::variants(
        module,
        "RenderedItem",
        &[
            ("RenderedUser", &["id: Int", "content: Node"]),
            (
                "RenderedAssistant",
                &[
                    "id: Int",
                    "frame: ResponseFrame",
                    "content: Node",
                    "footer: Node",
                ],
            ),
        ],
    )?;
    schema::record(module, "CacheWindow", CACHE_WINDOW)?;
    schema::record(module, "MessagesSnapshot", MESSAGES_SNAPSHOT)?;
    schema::variants(
        module,
        "MessageRow",
        &[("MessageRow", &["target: String", "text: String"])],
    )?;
    schema::record(module, "Moment", MOMENT)?;
    schema::record(module, "Pause", PAUSE)?;
    schema::record(module, "Retry", RETRY)?;
    schema::variants(
        module,
        "SessionActivity",
        &[
            ("Idle", &[]),
            (
                "Streaming",
                &["reasoning: Bool", "frame: pank/status.Optional(Int)"],
            ),
        ],
    )?;
    schema::variants(
        module,
        "Snippet",
        &[
            ("SingleLine", &["String"]),
            ("MultiLine", &["first: String", "full: String"]),
        ],
    )?;
    schema::variants(
        module,
        "LaunchCommand",
        &[
            ("LaunchTool", &["tool: String", "query: Snippet"]),
            ("LaunchBash", &["command: Snippet"]),
        ],
    )?;
    schema::record(module, "ShellOutput", SHELL_OUTPUT)?;
    schema::variants(
        module,
        "DelegationKind",
        &[
            ("SubagentsSpawn", &[]),
            ("SubagentsList", &[]),
            ("SubagentsSteer", &[]),
            ("SubagentsTerminate", &[]),
        ],
    )?;
    schema::variants(
        module,
        "EditLine",
        &[
            ("Created", &["path: String"]),
            ("Deleted", &["path: String"]),
            ("Updated", &["path: String"]),
            ("Moved", &["source: String", "destination: String"]),
            ("Added", &["line: Int", "value: String"]),
            ("Removed", &["line: Int", "value: String"]),
            ("Truncated", &[]),
        ],
    )?;
    schema::variants(
        module,
        "CallDetail",
        &[
            (
                "Delegation",
                &[
                    "kind: DelegationKind",
                    "role: pank/status.Optional(String)",
                    "phase: pank/status.Optional(String)",
                    "cwd: pank/status.Optional(String)",
                    "id: pank/status.Optional(String)",
                    "message: pank/status.Optional(Snippet)",
                    "raw: Snippet",
                ],
            ),
            ("Launch", &["commands: List(LaunchCommand)"]),
            (
                "BashCommand",
                &[
                    "command: Snippet",
                    "shell: pank/status.Optional(ShellOutput)",
                ],
            ),
            ("Script", &["source: Snippet", "paths: List(Snippet)"]),
            ("Edits", &["summary: Snippet", "lines: List(EditLine)"]),
            ("Generic", &["summary: Snippet"]),
        ],
    )?;
    schema::variants(
        module,
        "SettledOutcome",
        &[
            ("OpSuccess", &[]),
            ("OpError", &[]),
            ("OpRejected", &["reason: String"]),
            ("OpLaunchFailed", &["reason: String"]),
        ],
    )?;
    schema::variants(
        module,
        "LiveOperation",
        &[
            ("OpRunning", &["elapsed_ms: Int"]),
            ("OpSettled", &["elapsed_ms: Int", "outcome: SettledOutcome"]),
        ],
    )?;
    schema::variants(
        module,
        "RestoredOperation",
        &[(
            "RestoredOp",
            &["elapsed_ms: Int", "outcome: SettledOutcome"],
        )],
    )?;
    schema::variants(
        module,
        "IndexedLiveOp",
        &[("IndexedLiveOp", &["index: Int", "operation: LiveOperation"])],
    )?;
    schema::variants(
        module,
        "IndexedRestoredOp",
        &[(
            "IndexedRestoredOp",
            &["index: Int", "operation: RestoredOperation"],
        )],
    )?;
    schema::variants(
        module,
        "LiveCallState",
        &[
            ("CallRunning", &["elapsed_ms: Int"]),
            ("CallSucceeded", &["elapsed_ms: Int", "output: Snippet"]),
            ("CallFailed", &["elapsed_ms: Int", "output: Snippet"]),
        ],
    )?;
    schema::variants(
        module,
        "RestoredCallState",
        &[
            ("RestoredMissing", &[]),
            (
                "RestoredUnreported",
                &["elapsed_ms: pank/status.Optional(Int)", "output: Snippet"],
            ),
            (
                "RestoredSucceeded",
                &["elapsed_ms: pank/status.Optional(Int)", "output: Snippet"],
            ),
            (
                "RestoredFailed",
                &["elapsed_ms: pank/status.Optional(Int)", "output: Snippet"],
            ),
        ],
    )?;
    schema::variants(
        module,
        "CallStatus",
        &[
            (
                "Live",
                &["state: LiveCallState", "operations: List(IndexedLiveOp)"],
            ),
            (
                "Restored",
                &[
                    "state: RestoredCallState",
                    "operations: List(IndexedRestoredOp)",
                ],
            ),
        ],
    )?;
    schema::record(module, "LiveCall", LIVE_CALL)?;
    schema::record(module, "ActivitySnapshot", ACTIVITY_SNAPSHOT)?;
    schema::variants(
        module,
        "ActivityOutput",
        &[(
            "ActivityOutput",
            &["linger_seconds: Int", "rows: List(Node)"],
        )],
    )?;
    schema::variants(
        module,
        "WorkerState",
        &[
            ("WorkerRunning", &[]),
            ("WorkerSettling", &[]),
            ("WorkerReady", &[]),
            ("WorkerFailed", &[]),
            ("WorkerSaveFailed", &[]),
            ("WorkerClosed", &[]),
        ],
    )?;
    schema::record(module, "WorkerSettlement", WORKER_SETTLEMENT)?;
    schema::record(module, "WorkerCard", WORKER_CARD)?;
    schema::variants(
        module,
        "ToolCardItem",
        &[
            ("NoticeCard", &["text: String"]),
            (
                "CallCard",
                &["label: String", "detail: CallDetail", "status: CallStatus"],
            ),
            ("WorkerItem", &["worker: WorkerCard"]),
        ],
    )?;
    schema::variants(
        module,
        "ToolMode",
        &[("MainTools", &[]), ("SubagentTools", &[])],
    )?;
    schema::record(module, "ToolsSnapshot", TOOLS_SNAPSHOT)?;
    schema::variants(
        module,
        "ToolPanel",
        &[(
            "ToolPanel",
            &[
                "title: String",
                "help: String",
                "empty: String",
                "horizontal: Int",
                "vertical: Int",
            ],
        )],
    )?;
    schema::variants(
        module,
        "ToolsOutput",
        &[("ToolsOutput", &["panel: ToolPanel", "cards: List(Node)"])],
    )
}
