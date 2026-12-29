import pank/status as s

pub type Node {
  Empty
  Text(String)
  Row(List(Node))
  Column(List(Node))
  Target(name: String, child: Node)
  Style(role: String, child: Node)
  Highlight(language: String, code: String)
  Hyperlink(url: String, child: Node)
  Fill(child: Node)
  Fit(marker: String, child: Node)
  Grid(
    minimum: Int,
    bar: String,
    rule: String,
    cross: String,
    end: String,
    rows: List(List(Node)),
  )
}

pub type Inline {
  Plain(String)
  Bold(List(Inline))
  Italic(List(Inline))
  Strike(String)
  InlineCode(String)
  Url(String)
  Link(label: String, url: String)
}

pub type MarkdownBlock {
  Heading(level: Int, content: List(Inline))
  Item(indent: String, content: List(Inline))
  Quote(content: List(Inline))
  CodeOpen(language: String)
  CodeLine(language: String, code: String)
  CodeClose
  Table(rows: List(List(List(Inline))))
  Paragraph(content: List(Inline))
}

pub type ResponseFrame {
  ResponseFrame(panel: Bool, horizontal: Int, vertical: Int, highlight: Bool)
}

pub type ConversationItem {
  UserMessage(id: Int, blocks: List(MarkdownBlock))
  AssistantMessage(
    id: Int,
    width: Int,
    blocks: List(MarkdownBlock),
    elapsed_minutes: s.Optional(Int),
  )
}

pub type ConversationSnapshot {
  ConversationSnapshot(items: List(ConversationItem))
}

pub type RenderedItem {
  RenderedUser(id: Int, content: Node)
  RenderedAssistant(id: Int, frame: ResponseFrame, content: Node)
}

pub type CacheWindow {
  CacheWindow(
    provider: String,
    cached: Bool,
    lifetime: Int,
    sent: Int,
    now: Int,
  )
}

pub type MessagesSnapshot {
  MessagesSnapshot(
    feedback: List(String),
    hints: List(String),
    copied: List(String),
    errors: List(String),
    cache: s.Optional(CacheWindow),
  )
}

pub type MessageRow {
  MessageRow(target: String, text: String)
}

pub type Moment {
  Moment(
    date: String,
    day: String,
    month: String,
    time: String,
    weekday: String,
  )
}

pub type Pause {
  Pause(agent: s.Optional(String), provider: String, now: Moment, until: Moment)
}

pub type Retry {
  Retry(
    agent: s.Optional(String),
    attempt: Int,
    limit: Int,
    seconds: Int,
    status: s.Optional(Int),
    failure: String,
  )
}

pub type SessionActivity {
  Idle
  Streaming(reasoning: Bool, frame: s.Optional(Int))
}

pub type Snippet {
  SingleLine(String)
  MultiLine(first: String, full: String)
}

pub type LaunchCommand {
  LaunchTool(tool: String, query: Snippet)
  LaunchBash(command: Snippet)
}

pub type ShellOutput {
  ShellOutput(status: s.Optional(String), stdout: String, stderr: String)
}

pub type DelegationKind {
  SubagentsSpawn
  SubagentsList
  SubagentsSteer
  SubagentsTerminate
}

pub type EditLine {
  Created(path: String)
  Deleted(path: String)
  Updated(path: String)
  Moved(source: String, destination: String)
  Added(line: Int, value: String)
  Removed(line: Int, value: String)
  Truncated
}

pub type CallDetail {
  Delegation(
    kind: DelegationKind,
    role: s.Optional(String),
    phase: s.Optional(String),
    cwd: s.Optional(String),
    id: s.Optional(String),
    message: s.Optional(Snippet),
    raw: Snippet,
  )
  Launch(commands: List(LaunchCommand))
  BashCommand(command: Snippet, shell: s.Optional(ShellOutput))
  Script(source: Snippet, paths: List(Snippet))
  Edits(summary: Snippet, lines: List(EditLine))
  Generic(summary: Snippet)
}

pub type SettledOutcome {
  OpSuccess
  OpError
  OpRejected(reason: String)
  OpLaunchFailed(reason: String)
}

pub type LiveOperation {
  OpRunning(elapsed_ms: Int)
  OpSettled(elapsed_ms: Int, outcome: SettledOutcome)
}

pub type RestoredOperation {
  RestoredOp(elapsed_ms: Int, outcome: SettledOutcome)
}

pub type IndexedLiveOp {
  IndexedLiveOp(index: Int, operation: LiveOperation)
}

pub type IndexedRestoredOp {
  IndexedRestoredOp(index: Int, operation: RestoredOperation)
}

pub type LiveCallState {
  CallRunning(elapsed_ms: Int)
  CallSucceeded(elapsed_ms: Int, output: Snippet)
  CallFailed(elapsed_ms: Int, output: Snippet)
}

pub type RestoredCallState {
  RestoredMissing
  RestoredUnreported(elapsed_ms: s.Optional(Int), output: Snippet)
  RestoredSucceeded(elapsed_ms: s.Optional(Int), output: Snippet)
  RestoredFailed(elapsed_ms: s.Optional(Int), output: Snippet)
}

pub type CallStatus {
  Live(state: LiveCallState, operations: List(IndexedLiveOp))
  Restored(state: RestoredCallState, operations: List(IndexedRestoredOp))
}

pub type LiveCall {
  LiveCall(
    agent: s.Optional(String),
    label: String,
    detail: CallDetail,
    state: LiveCallState,
    operations: List(IndexedLiveOp),
  )
}

pub type ActivitySnapshot {
  ActivitySnapshot(
    session: SessionActivity,
    pauses: List(Pause),
    retries: List(Retry),
    call: s.Optional(LiveCall),
    width: Int,
  )
}

pub type ActivityOutput {
  ActivityOutput(linger_seconds: Int, rows: List(Node))
}

pub type WorkerState {
  WorkerRunning
  WorkerSettling
  WorkerReady
  WorkerFailed
  WorkerSaveFailed
  WorkerClosed
}

pub type WorkerSettlement {
  WorkerSettlement(
    error: s.Optional(String),
    save_error: s.Optional(String),
    cleanup_error: s.Optional(String),
    rejected: List(String),
  )
}

pub type WorkerCard {
  WorkerCard(
    id: String,
    session: s.Optional(String),
    cwd: s.Optional(String),
    role: String,
    model: String,
    state: WorkerState,
    message: String,
    output: String,
    tokens: s.Optional(Int),
    budget: Int,
    settlement: s.Optional(WorkerSettlement),
  )
}

pub type ToolCardItem {
  NoticeCard(text: String)
  CallCard(label: String, detail: CallDetail, status: CallStatus)
  WorkerItem(worker: WorkerCard)
}

pub type ToolMode {
  MainTools
  SubagentTools
}

pub type ToolsSnapshot {
  ToolsSnapshot(
    mode: ToolMode,
    expanded: Bool,
    width: Int,
    items: List(ToolCardItem),
  )
}

pub type ToolPanel {
  ToolPanel(
    title: String,
    help: String,
    empty: String,
    horizontal: Int,
    vertical: Int,
  )
}

pub type ToolsOutput {
  ToolsOutput(panel: ToolPanel, cards: List(Node))
}

pub fn reverse(items: List(a)) -> List(a) {
  reverse_loop(items, [])
}

fn reverse_loop(items: List(a), acc: List(a)) -> List(a) {
  case items {
    [] -> acc
    [head, ..tail] -> reverse_loop(tail, [head, ..acc])
  }
}

pub fn map(items: List(a), f: fn(a) -> b) -> List(b) {
  map_loop(items, f, [])
}

fn map_loop(items: List(a), f: fn(a) -> b, acc: List(b)) -> List(b) {
  case items {
    [] -> reverse(acc)
    [head, ..tail] -> map_loop(tail, f, [f(head), ..acc])
  }
}

pub fn append(left: List(a), right: List(a)) -> List(a) {
  let reversed = reverse(left)
  append_loop(reversed, right)
}

fn append_loop(reversed_left: List(a), acc: List(a)) -> List(a) {
  case reversed_left {
    [] -> acc
    [head, ..tail] -> append_loop(tail, [head, ..acc])
  }
}

pub fn first_line(snippet: Snippet) -> String {
  case snippet {
    SingleLine(line) -> line
    MultiLine(first, _) -> first <> " …"
  }
}

pub fn full_text(snippet: Snippet) -> String {
  case snippet {
    SingleLine(text) -> text
    MultiLine(_, full) -> full
  }
}

fn elapsed_pair(total: Int, base: Int, major: String, minor: String) -> String {
  let remainder = total % base
  let head = s.number(total / base) <> major
  case remainder {
    0 -> head
    _ -> head <> " " <> s.number(remainder) <> minor
  }
}

pub fn elapsed_label(ms: Int) -> String {
  case ms {
    n if n < 0 -> "0ms"
    n if n < 1000 -> s.number(n) <> "ms"
    n if n < 60_000 -> {
      let raw = { n + 50 } / 100
      let tenths = case raw > 599 {
        True -> 599
        False -> raw
      }
      let digit = tenths % 10
      let whole = s.number(tenths / 10)
      case digit {
        0 -> whole <> "s"
        _ -> whole <> "." <> s.number(digit) <> "s"
      }
    }
    n if n < 3_600_000 -> elapsed_pair(n / 1000, 60, "m", "s")
    n if n < 86_400_000 -> elapsed_pair(n / 60_000, 60, "h", "m")
    n -> elapsed_pair(n / 3_600_000, 24, "d", "h")
  }
}

pub fn delegation_detail(
  kind: DelegationKind,
  role: s.Optional(String),
  phase: s.Optional(String),
  cwd: s.Optional(String),
  id: s.Optional(String),
  raw: Snippet,
) -> String {
  case kind, role, phase {
    SubagentsList, _, _ -> ""
    SubagentsSpawn, s.Present(role_name), s.Present(phase_name) -> {
      let suffix = case cwd {
        s.Present(dir) -> "  " <> dir
        s.Absent -> ""
      }
      role_name <> "  Phase " <> phase_name <> suffix
    }
    _, _, _ ->
      case id {
        s.Present(target) -> target
        s.Absent -> full_text(raw)
      }
  }
}
