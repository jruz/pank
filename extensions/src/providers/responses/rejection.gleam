import pank/document
import pank/provider as p

fn prompt_rejection(error: document.Json, field: String) -> Bool {
  case document.get(error, field) {
    document.Str("invalid_prompt")
    | document.Str("prompt_rejected")
    | document.Str("content_policy_violation") -> True
    _ -> False
  }
}

pub fn classify(error: document.Json, otherwise: p.Reply) -> p.Reply {
  let rejected =
    prompt_rejection(error, "code") || prompt_rejection(error, "type")
  case document.get(error, "message"), rejected {
    document.Str(message), True if message != "" -> p.Refused(message)
    _, _ -> otherwise
  }
}

pub fn decode(status: String, body: document.Json) -> p.Reply {
  let detail = case
    document.child(body, "error", "message"),
    document.get(body, "detail")
  {
    document.Str(s), _ if s != "" -> ": " <> s
    _, document.Str(s) if s != "" -> ": " <> s
    _, _ -> ""
  }
  let failure = p.Rejected("HTTP " <> status <> detail)
  let error = document.get(body, "error")
  classify(error, failure)
}
