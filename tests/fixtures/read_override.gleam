import pank/document as d
import pank/listener as l

pub fn register() {
  l.Registered("initial", [
    l.Tool("read", "read override", "{\"type\":\"object\",\"properties\":{}}"),
    l.ToolOutcomes,
  ])
}

pub fn update(state: String, event: l.Event, _: l.Text) {
  case event {
    l.Invoke(_, _, _, _) ->
      l.Updated(state, [l.Respond("custom read", "details", "[]")])
    l.ToolSettled(id, name, l.Failed) ->
      l.Updated("failed " <> id <> " " <> name, [])
    _ -> l.Updated(state, [])
  }
}

pub fn scenarios() {
  [l.scenario("read", l.Invoke("1", "read", d.Obj([]), "[]"), [])]
}
