import pank/document
import pank/provider as p
import providers/responses/history
import providers/responses/rejection
import providers/responses/request
import providers/responses/stream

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

pub fn handle(name: String, event: p.Event) -> p.Reply {
  case event {
    p.Build(req) -> {
      let input = history.portable(req.history, [])
      request.body(req, input, [], [])
    }
    p.Stream(raw) -> stream.decode(raw)
    p.Normalize(item) -> p.Item(item)
    p.Parts(xs) -> {
      let texts = parts(name, xs)
      p.Content(document.Str(document.join(texts, "\n")))
    }
    p.Rejection(status, raw, _) -> rejection.decode(status, raw)
    p.ResetThreshold(_) -> p.SharedBudget
    p.QuotaSlot(_) -> p.Untracked
    p.Status(_) -> p.Windows([])
    _ -> p.Invalid("Unsupported provider operation for " <> name)
  }
}
