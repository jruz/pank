import pank/document as d
import pank/listener as l

pub fn register() {
  l.Registered(False, [
    l.Turns,
    l.Tool(
      "shout",
      "Repeat text loudly",
      "{\"type\":\"object\",\"properties\":{\"text\":{\"type\":\"string\"}},\"required\":[\"text\"]}",
    ),
  ])
}

pub fn update(active: Bool, event: l.Event, _: l.Text) {
  case event {
    l.TurnStarted(_) -> l.Updated(True, [])
    l.TurnFinished(_) -> l.Updated(False, [])
    l.Invoke(_, _, arguments, _) ->
      case active, d.get(arguments, "text") {
        True, d.Str("loud") -> l.Updated(active, [l.reply("LOUD!")])
        _, _ -> l.Updated(active, [l.Reject("expected loud in a running turn")])
      }
    _ -> l.Updated(active, [])
  }
}

pub fn scenarios() {
  let args = d.Obj([d.Field("text", d.Str("loud"))])
  [l.scenario("loud", l.TurnStarted(l.User), [l.Invoke("1", "shout", args, "[]")])]
}
