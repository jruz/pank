import pank/document
import pank/provider as p
import providers/responses
import providers/responses/history

fn action(s: p.State, kind: String, fields: List(document.Field)) {
  p.Activity(
    document.Obj([document.Field("type", document.Str(kind)), ..fields]),
    s,
  )
}

fn ignore(s: p.State) {
  action(s, "ignore", [])
}

fn control(id: String, kind: String, fields: List(document.Field)) {
  document.Obj([
    document.Field("type", document.Str("control_request")),
    document.Field("request_id", document.Str(id)),
    document.Field(
      "request",
      document.Obj([document.Field("subtype", document.Str(kind)), ..fields]),
    ),
  ])
}

fn launch(prompt: String, tools: document.Json) {
  let args = [
    document.Str("--output-format"),
    document.Str("stream-json"),
    document.Str("--verbose"),
    document.Str("--input-format"),
    document.Str("stream-json"),
    document.Str("--include-partial-messages"),
    document.Str("--tools="),
    document.Str("--allowedTools=mcp__pank"),
    document.Str("--permission-mode=dontAsk"),
    document.Str("--setting-sources="),
    document.Str("--strict-mcp-config"),
    document.Str("--disable-slash-commands"),
    document.Str(
      "--mcp-config={\"mcpServers\":{\"pank\":{\"type\":\"sdk\",\"name\":\"pank\"}}}",
    ),
  ]
  let init =
    control("initialize", "initialize", [
      document.Field("hooks", document.Null),
      document.Field("systemPrompt", document.Arr([document.Str(prompt)])),
      document.Field("systemPromptSnapshot", document.Flag(False)),
    ])
  let config =
    document.Obj([
      document.Field("command", document.Str("claude")),
      document.Field("arguments", document.Arr(args)),
      document.Field(
        "environment",
        document.Arr([
          document.Arr([
            document.Str("CLAUDE_AGENT_SDK_CLIENT_APP"),
            document.Str("pank"),
          ]),
          document.Arr([
            document.Str("ENABLE_TOOL_SEARCH"),
            document.Str("false"),
          ]),
        ]),
      ),
      document.Field(
        "hidden",
        document.Arr([
          document.Str("ANTHROPIC_API_KEY"),
          document.Str("ANTHROPIC_AUTH_TOKEN"),
          document.Str("CLAUDECODE"),
        ]),
      ),
      document.Field("identity", document.Encoded(tools)),
      document.Field(
        "missing",
        document.Str(
          "Claude Code is not installed. Install it and make sure the claude command is in PATH",
        ),
      ),
      document.Field(
        "interrupt",
        document.Encoded(control("interrupt", "interrupt", [])),
      ),
      document.Field("input", document.Arr([document.Encoded(init)])),
    ])
  p.Launched(
    config,
    p.State(
      tools,
      [],
      document.Null,
      document.Null,
      document.Null,
      document.Null,
      document.Null,
      [],
      [],
    ),
  )
}

fn select(id: p.ModelId, setting: p.Effort) {
  let p.ModelId(model) = id
  let p.Effort(effort) = setting
  let choice =
    control("model", "set_model", [document.Field("model", document.Str(model))])
  let level =
    control("effort", "apply_flag_settings", [
      document.Field(
        "settings",
        document.Obj([document.Field("effortLevel", document.Str(effort))]),
      ),
    ])
  p.Selection(
    document.Obj([
      document.Field(
        "arguments",
        document.Arr([
          document.Str("--model"),
          document.Str(model),
          document.Str("--effort"),
          document.Str(effort),
        ]),
      ),
      document.Field(
        "input",
        document.Arr([document.Encoded(choice), document.Encoded(level)]),
      ),
    ]),
  )
}

fn text(value: document.Json) {
  document.Obj([
    document.Field("type", document.Str("text")),
    document.Field("text", value),
  ])
}

fn message(content: List(document.Json)) {
  document.Obj([
    document.Field("type", document.Str("user")),
    document.Field(
      "message",
      document.Obj([
        document.Field("role", document.Str("user")),
        document.Field("content", document.Arr(content)),
      ]),
    ),
    document.Field("parent_tool_use_id", document.Null),
    document.Field("client_composed", document.Flag(True)),
  ])
}

fn developer(s: String) {
  "<developer-message>\n" <> s <> "\n</developer-message>"
}

fn note(item: document.Json, tail: List(document.Json)) {
  case document.get(item, "content") {
    document.Str(s) -> [text(document.Str(developer(s))), ..tail]
    _ -> tail
  }
}

fn content(xs: List(document.Json), acc: String) {
  case xs {
    [] -> acc
    [x, ..rest] -> {
      let next = acc <> document.field(x, "text")
      content(rest, next)
    }
  }
}

fn spoken(x: document.Json) {
  let value = case document.get(x, "content") {
    document.Arr(parts) -> content(parts, "")
    data -> document.string(data)
  }
  case document.get(x, "role") {
    document.Str("developer") -> developer(value)
    _ -> value
  }
}

fn transcribe(x: document.Json) {
  case document.get(x, "type"), document.get(x, "role") {
    document.Str("function_call"), _ ->
      "Tool call "
      <> document.field(x, "name")
      <> ": "
      <> document.field(x, "arguments")
    document.Str("function_call_output"), _ ->
      "Tool result: " <> document.field(x, "output")
    _, document.Str("assistant") -> "Assistant: " <> spoken(x)
    _, document.Str(_) -> "User: " <> spoken(x)
    _, _ -> ""
  }
}

fn prompts(
  xs: List(document.Json),
  restore: Bool,
  prior: Bool,
  history: List(String),
  tail: List(document.Json),
) {
  case xs {
    [] ->
      case history {
        [] -> tail
        _ -> [
          text(document.Str(
            "<conversation-history>\n"
            <> document.join(history, "\n\n")
            <> "\n</conversation-history>",
          )),
          ..tail
        ]
      }
    [x, ..rest] ->
      case prior, document.get(x, "role") {
        False, document.Str("user") | False, document.Str("developer") -> {
          let next = case spoken(x) {
            "" -> tail
            body -> [text(document.Str(body)), ..tail]
          }
          prompts(rest, restore, False, history, next)
        }
        _, _ if restore -> {
          let lines = case transcribe(x) {
            "" -> history
            line -> [line, ..history]
          }
          prompts(rest, restore, True, lines, tail)
        }
        _, _ -> prompts(rest, restore, False, history, tail)
      }
  }
}

fn remember(xs: List(document.Json), known: List(document.Json)) {
  case xs {
    [] -> known
    [x, ..rest] ->
      case document.get(x, "type") {
        document.Str("function_call_output") -> remember(rest, [x, ..known])
        _ -> remember(rest, known)
      }
  }
}

fn find(xs: List(document.Json), id: document.Json) {
  case xs {
    [] -> document.Null
    [x, ..rest] ->
      case document.get(x, "call_id") == id {
        True -> x
        False -> find(rest, id)
      }
  }
}

fn rpc(x: document.Json) {
  document.child(x, "request", "message")
}

fn call_id(x: document.Json) {
  let message = rpc(x)
  let meta = document.child(message, "params", "_meta")
  document.get(meta, "claudecode/toolUseId")
}

fn reply(raw: document.Json, data: document.Json) {
  let result =
    document.Obj([
      document.Field("jsonrpc", document.Str("2.0")),
      document.Field("id", {
        let message = rpc(raw)
        document.get(message, "id")
      }),
      document.Field("result", data),
    ])
  document.Obj([
    document.Field("type", document.Str("control_response")),
    document.Field(
      "response",
      document.Obj([
        document.Field("subtype", document.Str("success")),
        document.Field("request_id", document.get(raw, "request_id")),
        document.Field(
          "response",
          document.Obj([document.Field("mcp_response", result)]),
        ),
      ]),
    ),
  ])
}

fn answer(raw: document.Json, results: List(document.Json)) {
  let id = call_id(raw)
  let result = find(results, id)
  let value = case result {
    document.Null -> document.Str("Tool cancelled")
    _ -> document.get(result, "output")
  }
  reply(
    raw,
    document.Obj([
      document.Field("content", document.Arr([text(value)])),
      document.Field("isError", document.Flag(result == document.Null)),
    ]),
  )
}

fn answers(
  xs: List(document.Json),
  results: List(document.Json),
  acc: List(document.Json),
) {
  case xs {
    [] -> acc
    [x, ..rest] -> answers(rest, results, [answer(x, results), ..acc])
  }
}

fn input(
  s: p.State,
  restore: Bool,
  history: List(document.Json),
  first: document.Json,
  last: document.Json,
) {
  let results = remember(history, s.results)
  let tail = note(last, [])
  let reversed = history.reverse(history, [])
  let spoken = prompts(reversed, restore, False, [], tail)
  let parts = note(first, spoken)
  let state = p.State(..s, results: results, waiting: [])
  case s.waiting {
    [] -> {
      let usage =
        control("usage", "get_usage", [
          document.Field("skip_behaviors", document.Flag(True)),
        ])
      let body = case parts {
        [] -> [text(document.Str("Continue."))]
        _ -> parts
      }
      p.Lines(
        [usage, message(body)],
        p.State(
          ..state,
          items: [],
          error: document.Null,
          rejection: document.Null,
        ),
      )
    }
    calls -> {
      let lines = answers(calls, results, [])
      case parts {
        [] -> p.Lines(lines, state)
        _ -> p.Lines([message(parts), ..lines], state)
      }
    }
  }
}

fn count(value: document.Json) {
  case value {
    document.Num(n) -> n
    document.Null -> 0
    _ -> panic as "Invalid token count"
  }
}

fn usage(s: p.State) {
  case s.usage, s.tokens {
    document.Null, document.Null -> document.Null
    u, _ -> {
      let read = document.get(u, "cache_read_input_tokens")
      let written = document.get(u, "cache_creation_input_tokens")
      let input = document.get(u, "input_tokens")
      let tokens = case input, read, written {
        document.Null, document.Null, document.Null -> document.Null
        _, _, _ -> document.Num(count(input) + count(read) + count(written))
      }
      document.Obj([
        document.Field("input_tokens", tokens),
        document.Field(
          "input_tokens_details",
          document.Obj([
            document.Field("cached_tokens", read),
            document.Field("cache_write_tokens", written),
          ]),
        ),
        document.Field("output_tokens", s.tokens),
      ])
    }
  }
}

fn round(s: p.State, kind: String, extra: List(document.Field)) {
  let next =
    p.State(..s, items: [], usage: document.Null, tokens: document.Null)
  action(next, kind, [
    document.Field("output", document.Arr(history.reverse(s.items, []))),
    document.Field("usage", usage(s)),
    ..extra
  ])
}

fn tool_list(xs: List(document.Json), acc: List(document.Json)) {
  case xs {
    [] -> document.Arr(history.reverse(acc, []))
    [x, ..rest] -> {
      let tool =
        document.Obj([
          document.Field("name", document.get(x, "name")),
          document.Field("description", document.get(x, "description")),
          document.Field("inputSchema", document.get(x, "parameters")),
          document.Field(
            "_meta",
            document.Obj([
              document.Field(
                "anthropic/maxResultSizeChars",
                document.Num(500_000),
              ),
            ]),
          ),
        ])
      tool_list(rest, [tool, ..acc])
    }
  }
}

fn send(s: p.State, line: document.Json) {
  action(s, "reply", [
    document.Field("input", document.Arr([document.Encoded(line)])),
  ])
}

fn request(s: p.State, x: document.Json) {
  let message = rpc(x)
  case
    document.child(x, "request", "subtype"),
    document.get(message, "method")
  {
    document.Str("mcp_message"), document.Str("initialize") -> {
      let line =
        reply(
          x,
          document.Obj([
            document.Field("protocolVersion", document.Str("2025-06-18")),
            document.Field(
              "capabilities",
              document.Obj([document.Field("tools", document.Obj([]))]),
            ),
            document.Field(
              "serverInfo",
              document.Obj([
                document.Field("name", document.Str("pank")),
                document.Field("version", document.Str("1")),
              ]),
            ),
          ]),
        )
      send(s, line)
    }
    document.Str("mcp_message"), document.Str("tools/list") -> {
      let tools = document.items(s.tools)
      let definitions = tool_list(tools, [])
      let line = reply(x, document.Obj([document.Field("tools", definitions)]))
      send(s, line)
    }
    document.Str("mcp_message"), document.Str("tools/call") -> {
      let id = call_id(x)
      case
        find(s.results, id) == document.Null
        && find(s.items, id) != document.Null
      {
        True -> round(p.State(..s, waiting: [x, ..s.waiting]), "calls", [])
        False -> {
          let line = answer(x, s.results)
          send(s, line)
        }
      }
    }
    document.Str("mcp_message"), _ -> {
      let line = reply(x, document.Obj([]))
      send(s, line)
    }
    _, _ ->
      send(
        s,
        document.Obj([
          document.Field("type", document.Str("control_response")),
          document.Field(
            "response",
            document.Obj([
              document.Field("subtype", document.Str("error")),
              document.Field("request_id", document.get(x, "request_id")),
              document.Field(
                "error",
                document.Str("Pank does not support this request"),
              ),
            ]),
          ),
        ]),
      )
  }
}

fn blocks(xs: List(document.Json), acc: List(document.Json)) {
  case xs {
    [] -> acc
    [x, ..rest] ->
      case document.get(x, "type") {
        document.Str("text") ->
          blocks(rest, [
            document.Obj([
              document.Field("role", document.Str("assistant")),
              document.Field("content", document.get(x, "text")),
            ]),
            ..acc
          ])
        document.Str("tool_use") -> {
          let name = case document.get(x, "name") {
            document.Str("mcp__pank__" <> suffix) -> document.Str(suffix)
            other -> other
          }
          let call =
            document.Obj([
              document.Field("type", document.Str("function_call")),
              document.Field("call_id", document.get(x, "id")),
              document.Field("name", name),
              document.Field(
                "arguments",
                document.Encoded(document.get(x, "input")),
              ),
            ])
          blocks(rest, [call, ..acc])
        }
        _ -> blocks(rest, acc)
      }
  }
}

fn echoed(id: document.Json, xs: List(document.Json)) {
  case xs {
    [] -> False
    [x, ..rest] -> document.get(x, "tool_use_id") == id || echoed(id, rest)
  }
}

fn keep(
  xs: List(document.Json),
  settled: List(document.Json),
  acc: List(document.Json),
) {
  case xs {
    [] -> history.reverse(acc, [])
    [x, ..rest] -> {
      let id = document.get(x, "call_id")
      case id != document.Null && echoed(id, settled) {
        True -> keep(rest, settled, acc)
        False -> keep(rest, settled, [x, ..acc])
      }
    }
  }
}

fn stream(s: p.State, x: document.Json) {
  let delta = document.get(x, "delta")
  case
    document.get(x, "type"),
    document.child(x, "content_block", "type"),
    document.get(delta, "type")
  {
    document.Str("message_start"), _, _ -> {
      let u = document.child(x, "message", "usage")
      ignore(p.State(..s, usage: u, tokens: document.get(u, "output_tokens")))
    }
    document.Str("message_delta"), _, _ ->
      case document.child(x, "usage", "output_tokens") {
        document.Null -> ignore(s)
        n -> ignore(p.State(..s, tokens: n))
      }
    _, document.Str("thinking"), _ | _, _, document.Str("thinking_delta") ->
      action(s, "reasoning", [document.Field("active", document.Flag(True))])
    document.Str("content_block_stop"), _, _ ->
      action(s, "reasoning", [document.Field("active", document.Flag(False))])
    document.Str("content_block_start"), _, _ -> action(s, "message", [])
    _, _, document.Str("text_delta") ->
      action(s, "text", [document.Field("delta", document.get(delta, "text"))])
    _, _, _ -> ignore(s)
  }
}

fn failure(
  s: p.State,
  reason: document.Json,
  settled: Bool,
  limit: document.Json,
) {
  action(s, "failed", [
    document.Field("message", reason),
    document.Field("settled", document.Flag(settled)),
    document.Field("limit", limit),
  ])
}

fn result(s: p.State, x: document.Json) {
  case document.get(x, "is_error"), document.get(x, "queued_turn_count") {
    document.Flag(True), _ -> {
      let message = case
        s.error,
        document.get(x, "api_error"),
        document.get(x, "result"),
        document.array(x, "errors")
      {
        document.Str("authentication_failed"), _, _, _
        | _, document.Str("no_credential"), _, _
        -> document.Str("Claude Code is signed out. Run claude auth login")
        _, _, document.Null, [reason, ..] -> reason
        _, _, document.Null, [] ->
          document.Str("Claude Code reported no reason")
        _, _, reason, _ -> reason
      }
      let limit = case s.error, s.rejection {
        document.Str("rate_limit"), document.Obj(_) -> {
          let reset = case document.get(s.rejection, "errorCode") {
            document.Str("credits_required") -> document.Null
            _ -> document.get(s.rejection, "resetsAt")
          }
          document.Obj([document.Field("resets_at", reset)])
        }
        _, _ -> document.Null
      }
      failure(s, message, True, limit)
    }
    _, document.Null | _, document.Num(0) ->
      round(s, "finished", [
        document.Field(
          "session",
          document.Obj([
            document.Field("id", document.get(x, "session_id")),
            document.Field("message", s.anchor),
          ]),
        ),
      ])
    _, _ -> ignore(s)
  }
}

fn window(
  limits: document.Json,
  key: String,
  minutes: Int,
  tail: List(document.Json),
) {
  let data = document.get(limits, key)
  case document.get(data, "utilization") {
    document.Null -> tail
    used -> [
      document.Obj([
        document.Field("window_minutes", document.Num(minutes)),
        document.Field("used_percent", used),
        document.Field("reset_at", {
          let reset = document.get(data, "resets_at")
          timestamp(reset)
        }),
      ]),
      ..tail
    ]
  }
}

fn response(s: p.State, x: document.Json) {
  case document.get(x, "subtype"), document.get(x, "request_id") {
    document.Str("error"), document.Str("usage")
    | document.Str("error"), document.Str("interrupt")
    -> ignore(s)
    document.Str("error"), _ -> {
      let reason = document.get(x, "error")
      failure(s, reason, False, document.Null)
    }
    _, document.Str("initialize") -> action(s, "ready", [])
    _, document.Str("usage") -> {
      let limits = document.child(x, "response", "rate_limits")
      let week = window(limits, "seven_day", 10_080, [])
      let windows = window(limits, "five_hour", 300, week)
      action(s, "limits", [document.Field("windows", document.Arr(windows))])
    }
    _, _ -> ignore(s)
  }
}

fn line(s: p.State, x: document.Json) {
  let message = document.get(x, "message")
  let parts = document.array(message, "content")
  case document.get(x, "type") {
    document.Str("stream_event") -> {
      let event = document.get(x, "event")
      stream(s, event)
    }
    document.Str("assistant") ->
      case document.get(x, "error") {
        document.Null ->
          ignore(
            p.State(
              ..s,
              items: blocks(parts, s.items),
              anchor: document.get(x, "uuid"),
            ),
          )
        err -> ignore(p.State(..s, error: err))
      }
    document.Str("user") ->
      ignore(p.State(..s, items: keep(s.items, parts, [])))
    document.Str("control_request") -> request(s, x)
    document.Str("control_response") -> {
      let data = document.get(x, "response")
      response(s, data)
    }
    document.Str("rate_limit_event") -> {
      let info = document.get(x, "rate_limit_info")
      let rejection = case document.get(info, "status") {
        document.Str("rejected") -> info
        _ -> document.Null
      }
      ignore(p.State(..s, rejection: rejection))
    }
    document.Str("result") -> result(s, x)
    document.Str("system") ->
      case document.get(x, "subtype") {
        document.Str("status") -> action(s, "started", [])
        _ -> ignore(s)
      }
    _ -> ignore(s)
  }
}

pub fn handle(event: p.Event) -> p.Reply {
  case event {
    p.Describe(_) -> p.Profile("Claude", 3600, [], p.Process)
    p.Launch(prompt, tools) -> launch(prompt, tools)
    p.Select(model, effort) -> select(model, effort)
    p.Resume(session) ->
      p.Arguments([
        "--resume",
        document.field(session, "id"),
        "--resume-session-at=" <> document.field(session, "message"),
      ])
    p.Input(restore, xs, first, last, s) -> input(s, restore, xs, first, last)
    p.Line(x, s) -> line(s, x)
    p.QuotaSlot(300) -> p.Short
    p.QuotaSlot(10_080) -> p.Long
    _ -> responses.handle("claude", event)
  }
}

fn digits(s: String, left: Int, n: Int) {
  case left, s {
    0, _ -> #(n, s)
    _, "0" <> rest -> digits(rest, left - 1, n * 10)
    _, "1" <> rest -> digits(rest, left - 1, n * 10 + 1)
    _, "2" <> rest -> digits(rest, left - 1, n * 10 + 2)
    _, "3" <> rest -> digits(rest, left - 1, n * 10 + 3)
    _, "4" <> rest -> digits(rest, left - 1, n * 10 + 4)
    _, "5" <> rest -> digits(rest, left - 1, n * 10 + 5)
    _, "6" <> rest -> digits(rest, left - 1, n * 10 + 6)
    _, "7" <> rest -> digits(rest, left - 1, n * 10 + 7)
    _, "8" <> rest -> digits(rest, left - 1, n * 10 + 8)
    _, "9" <> rest -> digits(rest, left - 1, n * 10 + 9)
    _, _ -> panic as "Invalid reset time"
  }
}

fn component(text: String, size: Int, separator: String) {
  let #(n, suffix) = digits(text, size, 0)
  case suffix, separator {
    "-" <> rest, "-" | "T" <> rest, "T" | ":" <> rest, ":" -> #(n, rest)
    _, _ -> panic as "Invalid reset time separator"
  }
}

fn timestamp(value: document.Json) {
  case value {
    document.Str(s) -> {
      let #(year, rest) = component(s, 4, "-")
      let #(month, rest) = component(rest, 2, "-")
      let #(day, rest) = component(rest, 2, "T")
      let #(hour, rest) = component(rest, 2, ":")
      let #(minute, rest) = component(rest, 2, ":")
      let #(second, _) = digits(rest, 2, 0)
      let shifted = case month {
        m if m > 2 -> year
        _ -> year - 1
      }
      let era = shifted / 400
      let cycle = shifted - era * 400
      let elapsed = { 153 * { { month + 9 } % 12 } + 2 } / 5 + day - 1
      let days =
        era
        * 146_097
        + cycle
        * 365
        + cycle
        / 4
        - cycle
        / 100
        + elapsed
        - 719_468
      document.Num(days * 86_400 + hour * 3600 + minute * 60 + second)
    }
    _ -> document.Null
  }
}
