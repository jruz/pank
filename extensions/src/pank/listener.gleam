import pank/chat
import pank/document
import pank/list
import pank/scenario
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
  PlanReview(namespace: String)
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
  PlanRequest(
    name: String,
    arguments: document.Json,
    saved: document.Json,
    plan: document.Json,
  )
  PlanFinished(saved: document.Json, plan: document.Json)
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
  Display(List(chat.Node))
  SubmitWith(String, List(chat.Node))
  SteerWith(String, List(chat.Node))
}

pub type Update(a) {
  Updated(state: a, effects: List(Effect))
}

pub fn reply(content: String) {
  Respond(content, content, "[]")
}

pub type Envelope {
  Envelope(setup: List(Event), first: Event, rest: List(Event))
}

pub fn scenario(name: String, first: Event, rest: List(Event)) {
  scenario_after(name, [], first, rest)
}

pub fn scenario_after(name, setup, first, rest) {
  scenario.Scenario(name, Envelope(setup, first, rest))
}

pub fn replay(
  initial: a,
  events: Envelope,
  tools: Text,
  update: fn(a, Event, Text) -> Update(a),
) -> List(Effect) {
  case events.setup {
    [event, ..remaining] -> {
      let next = update(initial, event, tools)
      replay(next.state, Envelope(..events, setup: remaining), tools, update)
    }
    [] -> present(initial, events.first, events.rest, tools, update)
  }
}

fn present(state, event, rest, tools, update: fn(a, Event, Text) -> Update(a)) {
  let next = update(state, event, tools)
  case rest {
    [] -> next.effects
    [first, ..rest] -> {
      let effects = present(next.state, first, rest, tools, update)
      list.append(next.effects, effects)
    }
  }
}
