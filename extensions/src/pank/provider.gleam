import pank/document

pub type ModelId {
  ModelId(String)
}

pub type Effort {
  Effort(String)
}

pub type Request {
  Request(
    model: ModelId,
    effort: Effort,
    instructions: String,
    history: List(document.Json),
    tools: document.Json,
    settings: document.Json,
    cache: document.Json,
    elapsed_seconds: Int,
  )
}

pub type Model {
  Model(name: String, context: Int, levels: List(String))
}

pub type Interface {
  Http(
    endpoint: String,
    auth: Authentication,
    headers: List(Header),
    session: List(String),
    windows: List(Window),
    status: String,
  )
  Process
  Acp
  PollStatus(seconds: Int, transport: Interface)
}

pub type Authentication {
  Anonymous
  Chatgpt
  Bearer(String)
  Key(String, String)
}

pub type Header {
  Header(String, String)
}

pub type Window {
  Window(minutes: String, used: String, reset: String, path: String)
}

pub type Event {
  Build(Request)
  Stream(document.Json)
  Normalize(document.Json)
  Parts(List(document.Json))
  Rejection(status: String, body: document.Json, now: Int)
  Status(document.Json)
  QuotaSlot(Int)
  Describe(base: String)
  AcpConfig
  AcpUsage(document.Json)
  Launch(instructions: String, tools: document.Json)
  Select(model: ModelId, effort: Effort)
  Resume(document.Json)
  Input(
    restore: Bool,
    history: List(document.Json),
    note: document.Json,
    completion: document.Json,
    state: State,
  )
  Line(raw: document.Json, state: State)
  Replay(document.Json)
  ToolOutput(id: String, content: document.Json)
  Invocation(document.Json)
  Entry(document.Json)
  ResultEntry(
    id: String,
    content: document.Json,
    elapsed: Int,
    status: document.Json,
    details: document.Json,
  )
}

pub type State {
  State(
    tools: document.Json,
    items: List(document.Json),
    usage: document.Json,
    tokens: document.Json,
    error: document.Json,
    rejection: document.Json,
    anchor: document.Json,
    results: List(document.Json),
    waiting: List(document.Json),
  )
}

pub type Reply {
  Body(document.Json)
  Text(String)
  Failure(String)
  Failed(document.Json)
  Completed(output: List(document.Json), usage: document.Json)
  Limits(document.Json)
  Reasoning(Bool)
  Message
  Ignore
  Invalid(String)
  Item(document.Json)
  Content(document.Json)
  Rejected(String)
  Limited(String, document.Json)
  Short
  Long
  Untracked
  Windows(List(document.Json))
  Profile(label: String, cache: Int, models: List(Model), interface: Interface)
  Configuration(document.Json)
  Usage(document.Json)
  Launched(document.Json, State)
  Selection(document.Json)
  Arguments(List(String))
  Lines(List(document.Json), State)
  Activity(document.Json, State)
  Record(document.Json)
  Call(document.Json, document.Json)
  NoCall
  Refused(message: String)
  Balance(String)
  Unavailable
}
