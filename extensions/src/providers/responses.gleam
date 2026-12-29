import pank/document
import pank/provider as p

pub fn reverse(xs: List(a), acc: List(a)) -> List(a) {
  case xs {
    [] -> acc
    [x, ..rest] -> reverse(rest, [x, ..acc])
  }
}

pub fn portable(
  history: List(document.Json),
  acc: List(document.Json),
) -> List(document.Json) {
  case history {
    [] -> reverse(acc, [])
    [item, ..rest] ->
      case document.get(item, "type") {
        document.Str("provider_block") -> portable(rest, acc)
        _ -> portable(rest, [item, ..acc])
      }
  }
}

pub fn body(
  request: p.Request,
  history: List(document.Json),
  reasoning: List(document.Field),
  options: List(document.Field),
) -> p.Reply {
  let p.ModelId(model) = request.model
  let p.Effort(effort) = request.effort
  let fields = case request.cache {
    document.Null -> options
    key -> [document.Field("prompt_cache_key", key), ..options]
  }
  p.Body(
    document.Obj([
      document.Field("model", document.Str(model)),
      document.Field("instructions", document.Str(request.instructions)),
      document.Field("input", document.Arr(history)),
      document.Field("tools", request.tools),
      document.Field("store", document.Flag(False)),
      document.Field("stream", document.Flag(True)),
      document.Field(
        "reasoning",
        document.Obj([
          document.Field("effort", document.Str(effort)),
          ..reasoning
        ]),
      ),
      ..fields
    ]),
  )
}

fn delta(value: document.Json) -> p.Reply {
  case value {
    document.Str(s) -> p.Text(s)
    _ -> p.Invalid("Invalid text event: expected string at /delta")
  }
}

fn error(raw: document.Json) -> p.Reply {
  case document.get(raw, "message"), document.child(raw, "error", "message") {
    document.Str(s), _ | document.Null, document.Str(s) -> p.Failure(s)
    _, _ -> p.Invalid("Invalid error event: expected string at /message")
  }
}

fn completed(fields: List(document.Field)) -> Bool {
  case fields {
    [] -> True
    [document.Field("status", value), ..] -> value == document.Str("completed")
    [_, ..rest] -> completed(rest)
  }
}

pub fn stream(raw: document.Json) -> p.Reply {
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
            False -> p.Failed(response)
          }
        _, _ -> p.Invalid("Invalid completion: expected response.output array")
      }
    }
    document.Str("response.failed") | document.Str("response.incomplete") ->
      p.Failed(document.get(raw, "response"))
    document.Str("error") | document.Str("error.nested") | document.Null ->
      error(raw)
    document.Str(_) -> p.Ignore
    _ -> p.Invalid("Invalid response event: expected string at /type")
  }
}

fn parts(name: String, xs: List(document.Json)) -> List(String) {
  case xs {
    [] -> []
    [x, ..rest] -> {
      let value = case document.get(x, "type"), document.get(x, "text") {
        document.Str("text"), document.Str(s) -> s
        _, _ ->
          "Image omitted: " <> name <> " does not support image tool results."
      }
      [value, ..parts(name, rest)]
    }
  }
}

pub fn rejection(status: String, body: document.Json) -> p.Reply {
  let detail = case
    document.child(body, "error", "message"),
    document.get(body, "detail")
  {
    document.Str(s), _ if s != "" -> ": " <> s
    _, document.Str(s) if s != "" -> ": " <> s
    _, _ -> ""
  }
  p.Rejected("HTTP " <> status <> detail)
}

pub fn handle(name: String, event: p.Event) -> p.Reply {
  case event {
    p.Build(request) -> {
      let history = portable(request.history, [])
      body(request, history, [], [])
    }
    p.Stream(raw) -> stream(raw)
    p.Normalize(item) -> p.Item(item)
    p.Parts(xs) -> {
      let texts = parts(name, xs)
      p.Content(document.Str(document.join(texts, "\n")))
    }
    p.Rejection(status, raw, _) -> rejection(status, raw)
    p.ResetThreshold(_) -> p.SharedBudget
    p.QuotaSlot(_) -> p.Untracked
    p.Status(_) -> p.Windows([])
    _ -> p.Invalid("Unsupported provider operation for " <> name)
  }
}
