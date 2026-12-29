pub type HookEvent {
  Input
  Tool(name: String)
  Stop
}

pub type Plan {
  Skip
  Run(
    directories: List(String),
    program: String,
    arguments: List(String),
    timeout_seconds: Int,
    tool: String,
  )
}

pub type HookOutput {
  Empty
  ToolDecision(block: Bool, reason: String)
  StatusWarning(reason: String)
  Plain(text: String)
  Malformed(raw: String)
}

pub type Judgment {
  Allow
  Deny(reason: String)
  Warn(message: String)
}
