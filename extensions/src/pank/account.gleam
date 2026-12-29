import pank/document
import pank/provider

pub type Stage {
  Release(attempt: Int)
  Catalog(version: String, attempt: Int)
  Balance(base: String)
  Models(base: String)
  Endpoint
  Report(String)
  End
}

pub type Event {
  Subscribe
  Command(arguments: String, base: String)
  Resume(Stage)
  Response(
    stage: Stage,
    status: Int,
    failure: String,
    retry_after: Int,
    body: document.Json,
    base: String,
    saved: List(document.Json),
  )
  Stored(stage: Stage, base: String)
  InvalidBase
}

pub type Effect {
  Listen(String)
  Notice(text: String, next: Stage)
  Request(
    url: String,
    auth: provider.Authentication,
    headers: List(provider.Header),
    next: Stage,
  )
  Timer(milliseconds: Int, next: Stage)
  SaveModels(rows: List(document.Json), next: Stage)
  SaveBase(String)
  ResetBase
  Done
}

pub fn notice(message: String) {
  Notice(message, End)
}
