import pank/sources

pub type Subscription {
  Sessions
  Turns
}

pub type Registration {
  Registered(initial: String, subscriptions: List(Subscription))
}

pub type Outcome {
  Done
  Cancelled
  Failed
}

pub type Event {
  Opened
  Attached(Bool)
  Closing
  TurnStarted
  TurnFinished(Outcome)
  Elapsed(String)
  Denied(String)
}

pub type Scope {
  Session
  Turn
}

pub type Effect {
  Timer(key: String, milliseconds: Int, scope: Scope)
  Publish(name: String, value: sources.Fact)
  Withdraw(String)
}

pub type Update {
  Updated(state: String, effects: List(Effect))
}
