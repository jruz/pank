pub type Tokens {
  Unknown
  Count(Int)
}

pub type Reminder {
  NoReminder
  Remind(String)
}

pub type Origin {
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

pub type Stop {
  Stop(origin: Origin, active_subagents: Int, outcome: Outcome)
}

pub type Decision {
  Skip
  Notify
}
