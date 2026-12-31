import pank/lifecycle

pub fn command(event: lifecycle.HookEvent) -> lifecycle.Plan {
  let directories = ["hooks", "~/.pi/agent/agent-config-hooks"]
  case event {
    lifecycle.Input ->
      lifecycle.Run(
        directories: directories,
        program: "on_input",
        arguments: [],
        timeout_seconds: 300,
        tool: "",
      )
    lifecycle.Tool(name) ->
      lifecycle.Run(
        directories: directories,
        program: "on_tool",
        arguments: ["pank"],
        timeout_seconds: 300,
        tool: name,
      )
    lifecycle.Stop ->
      lifecycle.Run(
        directories: directories,
        program: "on_stop",
        arguments: ["pank"],
        timeout_seconds: 300,
        tool: "",
      )
  }
}

pub fn result(
  event: lifecycle.HookEvent,
  output: lifecycle.HookOutput,
) -> lifecycle.Judgment {
  case event, output {
    _, lifecycle.Empty -> lifecycle.Allow
    lifecycle.Tool(_), lifecycle.ToolDecision(False, _) -> lifecycle.Allow
    lifecycle.Tool(_), lifecycle.ToolDecision(True, reason) ->
      lifecycle.Deny(reason)
    lifecycle.Tool(_), _ -> lifecycle.Deny("Invalid on_tool decision")
    _, lifecycle.StatusWarning(reason) -> lifecycle.Warn(reason)
    _, lifecycle.Plain(text) -> lifecycle.Warn(text)
    _, lifecycle.Malformed(raw) -> lifecycle.Warn(raw)
    _, lifecycle.ToolDecision(_, reason) -> lifecycle.Warn(reason)
  }
}
