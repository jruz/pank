import pank/status

pub type Worker {
  Worker(
    session: String,
    role: String,
    state: String,
    cwd: String,
    message: String,
  )
}

pub type Change {
  CacheKey
  History
  InstructionsChanged(List(String))
  Model(String, String)
  Provider(String, String)
  Reasoning(String, String)
  Settings
  Tools
}

pub type Counts {
  Counts(
    input: status.Optional(Int),
    cached: status.Optional(Int),
    written: status.Optional(Int),
    output: status.Optional(Int),
    occupancy: status.Optional(Occupancy),
  )
}

pub type Occupancy {
  Occupancy(used: Int, size: Int)
}

pub type Request {
  Request(
    number: Int,
    usage: status.Optional(Counts),
    changed: status.Optional(List(Change)),
    restored: Bool,
  )
}

pub type Speaker {
  User
  Assistant
  Call(String, String)
  ResultOf(String, status.Optional(String))
}

pub type Entry {
  Entry(turn: Int, speaker: Speaker, continued: Bool, text: String)
}

pub type Match {
  Hit(Entry)
  Headline(Int, String)
}

pub type Session {
  Session(project: String, id: String, current: Bool, age: Int, message: Match)
}

pub type Rows(a) {
  Empty
  One(a)
  Both(Rows(a), Rows(a))
}

pub type Event {
  Instructions
  RoleResume(role: String, id: String, jobs: List(String))
  ResumeSaved(
    id: String,
    reader: String,
    workers: List(Worker),
    jobs: List(String),
    reference: Bool,
    entries: Rows(Entry),
    older: Bool,
    plan: status.Optional(String),
    note: status.Optional(String),
  )
  ReferencePrompt(id: String, message: String)
  Support(provider: String, model: String, editing: Bool)
  Project(
    session: status.Optional(String),
    note: status.Optional(String),
    workers: List(Worker),
    jobs: List(String),
  )
  Workflow(command: String, pending: Bool, empty: Bool)
  Answer(continuation: Bool, text: String)
  Limit(
    input: Int,
    added: Int,
    window: status.Optional(Int),
    reset_threshold: status.Optional(Int),
  )
  Projected(
    bytes: Int,
    window: status.Optional(Int),
    reset_threshold: status.Optional(Int),
  )
  Cache(List(Request))
  Usage(
    summary: String,
    input: status.Optional(Int),
    window: status.Optional(Int),
    requests: List(Request),
  )
  PageSize
  Index(Rows(Session))
  Page(
    id: String,
    turn: status.Optional(Int),
    number: Int,
    pages: Int,
    entries: Rows(Entry),
  )
}

pub type Decision {
  Skip
  Text(String)
  Projection(String, List(String))
  Compact
  Handoff
  Reset
  ListSessions
  Pick
  Reference
  Resume
  Notice(String)
  Sizes(Int, Int)
}

pub type Listing {
  Loading
  Failed(String)
  Ready
}

pub type Heading {
  Context(
    active: Int,
    total: Int,
    notice: String,
    input: status.Optional(Int),
    window: status.Optional(Int),
  )
  Sessions(
    command: String,
    filter: String,
    shown: Int,
    total: Int,
    listing: Listing,
  )
}

pub type Card {
  Turn(
    number: Int,
    bytes: Int,
    included: Bool,
    pending: Bool,
    selected: Bool,
    width: Int,
    text: String,
  )
  Saved(
    id: String,
    length: Int,
    age: Int,
    damaged: Bool,
    selected: Bool,
    width: Int,
    text: String,
  )
}

pub type Panel {
  Panel(title: String, help: String, empty: String, spacing: String)
}

pub type Span {
  Span(style: String, text: String)
  Fit(style: String, text: String, columns: Int, pad: Bool)
}
