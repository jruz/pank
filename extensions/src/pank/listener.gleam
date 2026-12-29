import pank/document
import pank/sources

pub type Subscription {
  Sessions
  Turns
  Settlement
  Workers
  Prompts
  ToolOutcomes
  Mailbox(directory: String)
  NeedsService
  Tool(name: String, description: String, parameters: String)
}

pub type Registration(a) {
  Registered(initial: a, subscriptions: List(Subscription))
}

pub type StartReason {
  Startup
  New
  Resume
}

pub type TurnOrigin {
  User
  Compact
  Continuation
  WorkerNotice
}

pub type Outcome {
  Done
  Cancelled
  Failed
}

pub type WorkerState {
  WorkerSpawned
  WorkerResumed
  WorkerCompleted
  WorkerCancelled
  WorkerFailed
  WorkerClosed
}

pub type PromptKind {
  ApiKeys
  LogViewer
  Modal
  Palette
}

pub type Event {
  Opened(StartReason)
  Attached(Bool)
  Closing
  TurnStarted(TurnOrigin)
  AttemptFinished(Outcome)
  TurnFinished(Outcome)
  AgentSettled(TurnOrigin, Outcome)
  WorkerTransition(id: String, role: String, state: WorkerState, active: Int)
  PromptOpened(PromptKind)
  PromptClosed(PromptKind)
  Elapsed(String)
  Denied(String)
  Invoke(call: String, name: String, arguments: document.Json, entries: String)
  Fetched(key: String, result: Response, now: Int)
  Inbox(document.Json)
  Identity(document.Json)
  Peers(document.Json)
  Queued(document.Json)
  PeerError(String)
  Submitted(String)
  Accepted
  ToolSettled(call: String, name: String, outcome: Outcome)
}

pub type Response {
  Received(document.Json)
  Refused(status: Int, retry_after: Int)
  Unavailable(String)
}

pub type Operation {
  Get(path: String)
  Post(path: String, body: document.Json)
}

pub type Text {
  Text(
    split: fn(String, String) -> List(String),
    contains: fn(String, String) -> Bool,
    bytes: fn(String) -> Int,
  )
}

pub type Scope {
  Session
  Turn
}

pub type Tone {
  Quiet
  Active
  Positive
  Negative
}

pub type Badge {
  Badge(prefix: String, label: String, tone: Tone, suffix: String)
}

pub type Effect {
  Timer(key: String, milliseconds: Int, scope: Scope)
  Publish(name: String, value: sources.Fact)
  Withdraw(String)
  Respond(content: String, details: String, entries: String)
  Reject(String)
  Report(name: String, data: document.Json)
  Fetch(key: String, request: Operation)
  CancelFetch(String)
  CancelTimer(String)
  Exchange(Operation)
  ListPeers
  Send(recipient: String, message: String, urgent: Bool, reply_to: String)
  Submit(String)
  Steer(String)
  Notice(String)
  Display(List(Badge))
  SubmitWith(String, List(Badge))
}

pub type Update(a) {
  Updated(state: a, effects: List(Effect))
}

pub fn reply(content: String) {
  Respond(content, content, "[]")
}

pub fn map(items: List(a), f: fn(a) -> b) -> List(b) {
  case items {
    [] -> []
    [x, ..xs] -> [f(x), ..map(xs, f)]
  }
}

pub fn filter(items: List(a), f: fn(a) -> Bool) -> List(a) {
  case items {
    [] -> []
    [x, ..xs] ->
      case f(x) {
        True -> [x, ..filter(xs, f)]
        False -> filter(xs, f)
      }
  }
}

pub fn length(items: List(a)) -> Int {
  case items {
    [] -> 0
    [_, ..xs] -> 1 + length(xs)
  }
}

pub fn take(items: List(a), n: Int) -> List(a) {
  case items, n {
    [x, ..xs], n if n > 0 -> [x, ..take(xs, n - 1)]
    _, _ -> []
  }
}

pub fn append(left: List(a), right: List(a)) -> List(a) {
  case left {
    [] -> right
    [x, ..xs] -> [x, ..append(xs, right)]
  }
}
