import pank/document
import pank/provider as p
import providers/responses/rejection

fn delta(value: document.Json) -> p.Reply {
  case value {
    document.Str(s) -> p.Text(s)
    _ -> p.Invalid("Invalid text event: expected string at /delta")
  }
}

fn error(raw: document.Json) -> p.Reply {
  case document.get(raw, "message"), document.child(raw, "error", "message") {
    document.Str(s), _ -> rejection.classify(raw, p.Failure(s))
    document.Null, document.Str(s) -> {
      let nested = document.get(raw, "error")
      rejection.classify(nested, p.Failure(s))
    }
    _, _ -> p.Invalid("Invalid error event: expected string at /message")
  }
}

fn failed(response: document.Json) -> p.Reply {
  let cause = document.get(response, "error")
  rejection.classify(cause, p.Failed(response))
}

fn completed(fields: List(document.Field)) -> Bool {
  case fields {
    [] -> True
    [document.Field("status", value), ..] -> value == document.Str("completed")
    [_, ..rest] -> completed(rest)
  }
}

pub fn decode(raw: document.Json) -> p.Reply {
  case document.get(raw, "type") {
    document.Str("response.output_text.delta") -> {
      let text = document.get(raw, "delta")
      delta(text)
    }
    document.Str("response.output_item.added") ->
      case document.child(raw, "item", "type") {
        document.Str("reasoning") -> p.Reasoning(True)
        _ -> p.Message
      }
    document.Str("reasoning.start")
    | document.Str("response.reasoning_text.delta")
    | document.Str("response.reasoning_summary_text.delta") -> p.Reasoning(True)
    document.Str("response.output_item.done")
    | document.Str("response.reasoning_text.done")
    | document.Str("response.reasoning_summary_text.done") -> p.Reasoning(False)
    document.Str("response.completed") -> {
      let response = document.get(raw, "response")
      case response, document.get(response, "output") {
        document.Obj(fields), document.Arr(items) ->
          case completed(fields) {
            True -> p.Completed(items, document.get(response, "usage"))
            False -> failed(response)
          }
        _, _ -> p.Invalid("Invalid completion: expected response.output array")
      }
    }
    document.Str("response.failed") | document.Str("response.incomplete") ->
      case document.get(raw, "response") {
        document.Obj(_) as response -> failed(response)
        _ -> p.Invalid("Invalid failure: expected object at /response")
      }
    document.Str("error") | document.Str("error.nested") | document.Null ->
      error(raw)
    document.Str(_) -> p.Ignore
    _ -> p.Invalid("Invalid response event: expected string at /type")
  }
}
