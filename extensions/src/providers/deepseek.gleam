import pank/document
import pank/provider as p
import providers/responses

fn settle(
  ids: List(document.Json),
  id: document.Json,
  acc: List(document.Json),
) {
  case ids {
    [] -> acc
    [x, ..rest] ->
      case id == x {
        True -> settle(rest, id, acc)
        False -> settle(rest, id, [x, ..acc])
      }
  }
}

fn order(
  xs: List(document.Json),
  waiting: List(document.Json),
  held: List(document.Json),
  acc: List(document.Json),
) -> List(document.Json) {
  case xs {
    [] -> {
      let tail = responses.reverse(held, [])
      responses.reverse(acc, tail)
    }
    [x, ..rest] -> {
      let id = document.get(x, "call_id")
      case document.get(x, "type"), waiting, document.get(x, "role") {
        document.Str("reasoning"), _, _ -> order(rest, waiting, held, acc)
        document.Str("provider_block"), _, _ ->
          case document.get(x, "provider"), document.get(x, "block") {
            document.Str("deepseek"), document.Str(data) ->
              order(rest, waiting, held, [document.Parsed(data), ..acc])
            _, _ -> order(rest, waiting, held, acc)
          }
        document.Str("function_call"), _, _ ->
          order(rest, [id, ..waiting], held, [x, ..acc])
        document.Str("function_call_output"), _, _ ->
          case settle(waiting, id, []) {
            [] -> {
              let released = responses.reverse(held, [])
              let next = responses.reverse(released, [x, ..acc])
              order(rest, [], [], next)
            }
            remaining -> order(rest, remaining, held, [x, ..acc])
          }
        _, [_, ..], document.Str(_) -> order(rest, waiting, [x, ..held], acc)
        _, _, _ -> order(rest, waiting, held, [x, ..acc])
      }
    }
  }
}

fn normalize(x: document.Json) {
  let kind = document.get(x, "type")
  case kind {
    document.Str("reasoning") ->
      document.Obj([
        document.Field("type", document.Str("provider_block")),
        document.Field("provider", document.Str("deepseek")),
        document.Field("block", document.Encoded(x)),
      ])
    document.Str("message") ->
      document.Obj([
        document.Field("type", kind),
        document.Field("role", document.Str("assistant")),
        document.Field("content", document.get(x, "content")),
      ])
    document.Str("function_call") ->
      document.Obj([
        document.Field("type", kind),
        document.Field("call_id", document.get(x, "call_id")),
        document.Field("name", document.get(x, "name")),
        document.Field("arguments", document.get(x, "arguments")),
      ])
    _ -> x
  }
}

pub fn handle(event: p.Event) -> p.Reply {
  case event {
    p.Describe(base) -> {
      let url = case base {
        "" -> "https://api.deepseek.com"
        _ -> base
      }
      p.Profile(
        "DeepSeek",
        7200,
        [],
        p.Http(
          url <> "/responses",
          p.Bearer("DEEPSEEK_API_KEY"),
          [],
          [],
          [],
          "",
        ),
      )
    }
    p.Build(req) -> {
      let history = order(req.history, [], [], [])
      responses.body(p.Request(..req, cache: document.Null), history, [], [])
    }
    p.Normalize(x) -> p.Item(normalize(x))
    p.Rejection(status, body, _) ->
      case status {
        "401" <> _ | "403" <> _ ->
          p.Rejected("HTTP " <> status <> ": Check DEEPSEEK_API_KEY")
        _ -> responses.rejection(status, body)
      }
    _ -> responses.handle("deepseek", event)
  }
}
