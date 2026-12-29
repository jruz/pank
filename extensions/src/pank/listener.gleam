import pank/sources

pub type Subscription {
  Sessions
  Turns
  Settlement
  Workers
  Prompts
  ToolOutcomes
  Tool(name: String, description: String, parameters: String)
}

pub type Registration {
  Registered(initial: String, subscriptions: List(Subscription))
}

pub type StartReason {
  Startup
  New
  Resume
  Handoff
}

pub type TurnOrigin {
  User
  Compact
  Summary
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
  Invoke(call: String, name: String, arguments: String, entries: String)
  ToolSettled(call: String, name: String, outcome: Outcome)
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
}

pub type Update {
  Updated(state: String, effects: List(Effect))
}
