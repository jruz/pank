import pank/document as d
import pank/provider as p
import providers/agy
import providers/claude
import providers/codex
import providers/deepseek
import providers/openai

fn tool(name, property) {
  let schema = d.Obj([d.Field("required", d.Arr([d.Str(property)]))])
  d.Obj([
    d.Field("type", d.Str("function")),
    d.Field("name", d.Str(name)),
    d.Field("description", d.Str(name)),
    d.Field("parameters", schema),
  ])
}

fn check_selection(handle, selected) {
  let request =
    p.Request(
      p.ModelId("fixture"),
      p.Effort("high"),
      "instructions",
      [],
      d.Arr(selected),
      d.Obj([]),
      d.Null,
      0,
    )
  let body = case handle(p.Build(request)) {
    p.Body(body) -> body
    _ -> panic as "Expected p.Body(body)"
  }
  assert d.get(body, "tools") == d.Arr(selected)
}

fn check_selections(handle) {
  let read = tool("read", "path")
  let code = tool("codemode", "source")
  check_selection(handle, [read, code])
  check_selection(handle, [read])
  check_selection(handle, [code])
  check_selection(handle, [])
}

pub fn responses_providers_preserve_the_callers_selection_test() {
  check_selections(codex.handle)
  check_selections(openai.handle)
  check_selections(deepseek.handle)
}

pub fn claude_lists_selected_tools_with_mcp_schemas_test() {
  let read = tool("read", "path")
  let code = tool("codemode", "source")
  let state = case claude.handle(p.Launch("", d.Arr([read, code]))) {
    p.Launched(_, state) -> state
    _ -> panic as "Expected p.Launched(_, state)"
  }
  let message = d.Obj([d.Field("method", d.Str("tools/list"))])
  let request =
    d.Obj([
      d.Field("subtype", d.Str("mcp_message")),
      d.Field("message", message),
    ])
  let line =
    d.Obj([
      d.Field("type", d.Str("control_request")),
      d.Field("request", request),
    ])
  let reply = case claude.handle(p.Line(line, state)) {
    p.Activity(reply, _) -> reply
    _ -> panic as "Expected p.Activity(reply, _)"
  }
  let response = case d.array(reply, "input") {
    [d.Encoded(response)] -> response
    _ -> panic as "Expected [d.Encoded(response)]"
  }
  let data = d.child(response, "response", "response")
  let #(direct, script) = case
    d.array(d.child(data, "mcp_response", "result"), "tools")
  {
    [direct, script] -> #(direct, script)
    _ -> panic as "Expected [direct, script]"
  }
  assert d.field(direct, "name") == "read"
  assert d.get(direct, "inputSchema") == d.get(read, "parameters")
  assert d.field(script, "name") == "codemode"
  assert d.get(script, "inputSchema") == d.get(code, "parameters")
}

pub fn antigravity_uses_acp_test() {
  assert case agy.handle(p.Describe("")) {
    p.Profile(_, _, _, p.Acp) -> True
    _ -> False
  }
}
