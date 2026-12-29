pub type Destination {
  Chat
  Hidden
  Tools
}

pub type Interface {
  Interface(
    complete: Destination,
    settled: Destination,
    internal_role: String,
    reference: String,
    resume: String,
    roster: String,
    worker_limit: Int,
    border: String,
    loading: String,
    error_color: String,
    interrupt_workers: String,
    interrupt: String,
    selection: String,
    selection_style: String,
    pending: List(String),
    overflow: String,
    failed: String,
    copied: String,
    exit: String,
    closing: String,
    cancelled: String,
    prompt: String,
  )
}

pub type Prompt {
  Prompt(mode: String, armed: String, working: Bool)
}

pub type Event {
  Reloaded(String)
  Reload(String)
  Sessions(String)
  Reference(String)
  Resume(String)
  Checkpoint(String)
  Reset(String)
  Startup(String)
  Selection(String)
  Save(String)
  Recovered(String)
  Transferred(String)
  Oversized
  Steered
  Summary
  Handoff(String)
  Turn
  Manual(Tokens)
  Agent(Tokens)
  Budget(Tokens)
}

pub type Tokens {
  Unknown
  Count(Int)
}
