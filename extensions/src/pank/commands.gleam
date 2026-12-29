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

pub type Messenger {
  Messenger(
    session: String,
    directory: String,
    unread: String,
    received: String,
    sent: String,
    acknowledged: String,
    peers: List(Peer),
    recent: List(String),
  )
}

pub type Watch {
  Watch(
    label: String,
    state: String,
    checked: Optional(Int),
    pipelines: List(String),
  )
}

pub type RecentEvent {
  RecentEvent(time: Int, text: String)
}

pub type Woodpecker {
  Woodpecker(watches: List(Watch), recent: List(RecentEvent))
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

pub type Environment {
  Environment(
    session_id: String,
    now: Int,
    model: ModelInfo,
    messenger: Optional(Messenger),
    woodpecker: Optional(Woodpecker),
  )
}

pub type Subagent {
  Subagent(
    id: String,
    role: String,
    message: String,
    state: String,
    session: Optional(String),
    cwd: Optional(String),
  )
}

pub fn number(n: Int) -> String {
  case n < 0 {
    True -> "-" <> number(0 - n)
    False ->
      case n {
        0 -> "0"
        1 -> "1"
        2 -> "2"
        3 -> "3"
        4 -> "4"
        5 -> "5"
        6 -> "6"
        7 -> "7"
        8 -> "8"
        9 -> "9"
        _ -> number(n / 10) <> number(n % 10)
      }
  }
}

pub fn join(items: List(String), separator: String) -> String {
  case items {
    [] -> ""
    [only] -> only
    [first, ..rest] -> first <> separator <> join(rest, separator)
  }
}
