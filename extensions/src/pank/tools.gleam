import pank/document

pub type Strategy {
  Exact
  Hashline
  Patch
  All
}

pub type Event {
  Registry(strategy: Strategy, minimum: Int)
  Phase(String)
  Roles(document.Json)
  Delegation(document.Json)
  Delegate(name: String, arguments: document.Json)
  ResultOf(name: String, arguments: document.Json, response: document.Json)
  Instructions(omitted: String, prompt: String)
  Schedule(calls: Int, messages: Int)
  Round(calls: Int, messages: Int)
  JobRequest(arguments: document.Json, running: Int)
  JobNotice(String)
  WorkerFailure(document.Json)
  WorkerShutdown(id: String, messages: document.Json, role: String)
  WorkerNotice(document.Json)
  Timeout
  JobCommand(route: String, arguments: document.Json)
  JobComplete(row: document.Json, mode: String)
  JobFeedback(document.Json)
  Delivery(String)
  Alert(kind: String, reference: String, line: String)
  ShellResult(document.Json)
  SummaryRules
  Summary(document.Json)
  LogReference(String)
  LogHeading(
    path: String,
    cursor: String,
    editing: Bool,
    query: String,
    message: String,
  )
  LogKey(key: String, editing: Bool)
  LogErrors
  Startup
  Describe(server: String, tool: document.Json)
  Received(server: String, response: document.Json)
  Assignment(scope: String, verification: String)
  JobPanel(document.Json)
  JobKey(String)
}
