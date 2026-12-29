import pank/document as d
import pank/provider as p
import providers/responses

fn calls(xs: List(d.Json)) {
  case xs {
    [] -> []
    [d.Obj([d.Field("invoke", d.Obj(fields))]), ..rest] -> [
      d.Obj([d.Field("type", d.Str("function_call")), ..fields]),
      ..calls(rest)
    ]
    [x, ..rest] -> [x, ..calls(rest)]
  }
}

pub fn handle(event: p.Event) -> p.Reply {
  case event {
    p.Describe(_) ->
      p.Profile(
        "Codex",
        1800,
        [],
        p.Http(
          "https://fixture.invalid/backend-api/codex/responses",
          p.Anonymous,
          [],
          [],
          [],
          "",
        ),
      )
    p.Stream(x) ->
      case d.get(x, "kind") {
        d.Str("response.completed") -> {
          let body = d.child(x, "response", "body")
          let output = d.array(body, "output")
          p.Completed(calls(output), d.Null)
        }
        _ -> p.Ignore
      }
    _ -> responses.handle("codex", event)
  }
}
