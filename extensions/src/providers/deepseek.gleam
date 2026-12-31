import pank/balance
import pank/document
import pank/list
import pank/provider as p
import providers/responses
import providers/responses/rejection
import providers/responses/request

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
      let tail = list.reverse(held)
      list.reverse_onto(acc, tail)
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
              let released = list.reverse(held)
              let next = list.reverse_onto(released, [x, ..acc])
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

fn amount(currency: String, value: String) {
  case currency {
    "USD" -> "$" <> value
    "CNY" -> "¥" <> value
    "EUR" -> "€" <> value
    _ -> currency <> " " <> value
  }
}

fn preferred(entries: List(document.Json), first: p.Reply) {
  case entries {
    [] -> first
    [entry, ..rest] ->
      case balance.read(entry), first {
        Ok(#("USD", value)), _ -> p.Balance(amount("USD", value))
        Ok(#(currency, value)), p.Unavailable ->
          preferred(rest, p.Balance(amount(currency, value)))
        Ok(_), _ -> preferred(rest, first)
        Error(Nil), _ -> p.Invalid("Invalid balance")
      }
  }
}

fn report(body: document.Json) {
  case document.get(body, "is_available"), document.get(body, "balance_infos") {
    document.Flag(False), _ -> p.Unavailable
    document.Flag(True), document.Arr([]) -> p.Balance("not-available")
    document.Flag(True), document.Arr(entries) ->
      preferred(entries, p.Unavailable)
    _, _ -> p.Invalid("Invalid account")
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
        p.PollStatus(
          30,
          p.Http(
            url <> "/responses",
            p.Bearer("DEEPSEEK_API_KEY"),
            [],
            [],
            [],
            url <> "/user/balance",
          ),
        ),
      )
    }
    p.Build(req) -> {
      let input = order(req.history, [], [], [])
      request.body(p.Request(..req, cache: document.Null), input, [], [])
    }
    p.Status(body) -> report(body)
    p.Normalize(x) -> p.Item(normalize(x))
    p.Rejection(status, body, _) ->
      case status {
        "401" <> _ | "403" <> _ ->
          p.Rejected("HTTP " <> status <> ": Check DEEPSEEK_API_KEY")
        _ -> rejection.decode(status, body)
      }
    _ -> responses.handle("deepseek", event)
  }
}
