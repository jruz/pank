import pank/document
import pank/editor

pub type Optional(a) {
  Absent
  Present(a)
}

pub type Arguments {
  NoArgs
  OptionalArgs
  RequiredArgs
}

pub type Target {
  ApiKeys
  Cache
  Context
  Continue
  Editor(editor.Binding)
  Extension
  Help
  Instructions
  Job
  Jobs
  Log
  Model(String)
  New
  Notice
  Omit
  Palette
  Preview
  Reference
  ReferenceCurrent
  Reload
  Restore
  Resume
  Sessions
  StopJob
  Subagents
  Usage
  Workflow
  Alias(String)
  PeerNotice
}

pub type Command {
  Command(
    id: String,
    name: String,
    title: String,
    shortcut: String,
    help: String,
    group: String,
    usage: String,
    arguments: Arguments,
    target: Target,
  )
}

pub type InputDecision {
  Send(text: String)
  Invoke(id: String, args: String)
  NoticeText(text: String)
  Reject(reason: String)
}

pub type Setting {
  Setting(value: String, source: String)
}

pub type Peer {
  Online(id: String, status: String, project_path: String)
  Unreachable(id: String, error: String)
}

pub type ModelInfo {
  ModelInfo(
    provider: String,
    name: String,
    effort: String,
    effort_source: Optional(String),
    reasoning_summary: Optional(Setting),
    verbosity: Optional(Setting),
    service_tier: Optional(Setting),
    context: Optional(String),
    maximum: Optional(String),
  )
}

pub type Mailbox {
  Mailbox(directory: String, peers: List(Peer))
}

pub type Environment {
  Environment(
    session_id: String,
    now: Int,
    model: ModelInfo,
    report: document.Json,
    mailbox: Optional(Mailbox),
  )
}

pub type Subagent {
  Subagent(
    id: String,
    role: String,
    message: String,
    state: String,
    matches: Optional(Bool),
    session: Optional(String),
    cwd: Optional(String),
  )
}
