import pank/document as d
import pank/provider as p
import providers/codex

const read =
  d.Obj([d.Field("type", d.Str("function")), d.Field("name", d.Str("read"))])

fn build(effort, elapsed, tools) {
  let settings =
    d.Obj([
      d.Field("reasoning-summary", d.Obj([d.Field("value", d.Str("auto"))])),
    ])
  let request =
    p.Request(
      p.ModelId("gpt-6.3-astra"),
      p.Effort(effort),
      "instructions",
      [],
      d.Arr(tools),
      settings,
      d.Str("cache"),
      elapsed,
    )
  let event = p.Build(request)
  let body = case codex.handle(event) {
    p.Body(value) -> value
    _ -> panic as "Expected a Codex request body"
  }
  assert d.get(body, "store") == d.Flag(False)
  assert d.get(body, "stream") == d.Flag(True)
  assert d.child(body, "reasoning", "summary") == d.Str("auto")
  assert d.get(body, "prompt_cache_key") == d.Str("cache")
  body
}

pub fn persistent_uses_codex_wire_effort_and_local_time_test() {
  let body = build("persistent", 60, [read])
  assert d.child(body, "reasoning", "effort") == d.Str("disabled")
  assert d.child(body, "reasoning", "experimental") == d.Null
  assert d.array(body, "tools") == [read]
  let assert "instructions\n\n<persistent_mode>" <> _ =
    d.field(body, "instructions")
  let next = build("persistent", 61, [])
  assert d.get(body, "instructions") != d.get(next, "instructions")
  assert d.array(next, "tools") == []
}

pub fn fixed_effort_keeps_the_selected_tools_test() {
  let body = build("max", 0, [read])
  assert d.field(body, "instructions") == "instructions"
  assert d.child(body, "reasoning", "effort") == d.Str("max")
  assert d.child(body, "reasoning", "experimental") == d.Null
  assert d.get(body, "include") == d.Null
  assert d.array(body, "tools") == [read]
}
