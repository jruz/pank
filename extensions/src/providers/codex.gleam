import pank/document
import pank/provider as p
import providers/responses
import providers/responses/history
import providers/responses/rejection
import providers/responses/request
import providers/responses/stream

fn setting(req: p.Request, name: String) {
  document.child(req.settings, name, "value")
}

fn persistent(req: p.Request) {
  let remaining = 86_400 - req.elapsed_seconds
  let budget = case remaining > 0 {
    True ->
      "Time remaining in this turn: "
      <> document.decimal(remaining)
      <> " seconds."
    False ->
      "The turn budget has expired. Report progress and any remaining work now."
  }
  let goal =
    "<persistent_mode>\nWork through the requested task, verify the result, and correct problems within scope before finishing. Respect approval requirements and stop when the task is complete or blocked.\n"
  let instructions =
    req.instructions <> "\n\n" <> goal <> budget <> "\n</persistent_mode>"
  p.Request(..req, effort: p.Effort("disabled"), instructions: instructions)
}

fn build(req: p.Request) {
  let reasoning = case setting(req, "reasoning-summary") {
    document.Null | document.Str("none") -> []
    summary -> [document.Field("summary", summary)]
  }
  let options = case setting(req, "verbosity") {
    document.Null -> []
    verbosity -> [
      document.Field(
        "text",
        document.Obj([document.Field("verbosity", verbosity)]),
      ),
    ]
  }
  let options = case setting(req, "service-tier") {
    document.Null -> options
    tier -> [document.Field("service_tier", tier), ..options]
  }
  let input = history.portable(req.history, [])
  let wire = case req.effort {
    p.Effort("persistent") -> persistent(req)
    _ -> req
  }
  request.body(wire, input, reasoning, options)
}

fn pair(major: Int, unit: String, minor: Int, suffix: String) {
  let extra = case minor {
    0 -> ""
    _ -> " " <> document.decimal(minor) <> suffix
  }
  document.decimal(major) <> unit <> extra
}

fn duration(seconds: Int) {
  let minutes = seconds / 60
  let hours = minutes / 60
  case minutes {
    n if n < 1 -> "less than a minute"
    n if n < 60 -> document.decimal(n) <> "m"
    n if hours < 24 -> pair(hours, "h", n % 60, "m")
    _ -> pair(hours / 24, "d", hours % 24, "h")
  }
}

fn reject(status: String, body: document.Json, now: Int) {
  let err = document.get(body, "error")
  case document.get(err, "type") {
    document.Str("usage_limit_reached") -> {
      let reset = case document.get(err, "resets_in_seconds") {
        document.Num(s) -> document.Num(now + s)
        _ -> document.get(err, "resets_at")
      }
      case reset {
        document.Num(at) ->
          p.Limited(
            "Codex usage limit reached, resets in " <> duration(at - now),
            reset,
          )
        _ -> p.Limited("Codex usage limit reached", document.Null)
      }
    }
    _ -> rejection.decode(status, body)
  }
}

fn window(data: document.Json, tail: List(document.Json)) {
  case data, document.get(data, "limit_window_seconds") {
    document.Null, _ -> tail
    _, document.Num(s) -> [
      document.Obj([
        document.Field("window_minutes", document.Num(s / 60)),
        document.Field("used_percent", document.get(data, "used_percent")),
        document.Field("reset_at", document.get(data, "reset_at")),
      ]),
      ..tail
    ]
    _, _ -> panic as "Missing limit_window_seconds"
  }
}

fn window_headers(name: String) {
  let prefix = "x-codex-" <> name
  p.Window(
    prefix <> "-window-minutes",
    prefix <> "-used-percent",
    prefix <> "-reset-at",
    "/" <> name,
  )
}

pub fn handle(event: p.Event) -> p.Reply {
  case event {
    p.Describe(_) ->
      p.Profile(
        "OpenAI (Subscription)",
        3600,
        [],
        p.Http(
          "https://chatgpt.com/backend-api/codex/responses",
          p.Chatgpt,
          [p.Header("OpenAI-Beta", "responses=experimental")],
          ["session-id", "thread-id"],
          [window_headers("primary"), window_headers("secondary")],
          "https://chatgpt.com/backend-api/wham/usage",
        ),
      )
    p.Build(req) -> build(req)
    p.Stream(raw) ->
      case document.get(raw, "type") {
        document.Str("codex.rate_limits") ->
          p.Limits(document.get(raw, "rate_limits"))
        _ -> stream.decode(raw)
      }
    p.Status(raw) -> {
      let limits = document.get(raw, "rate_limit")
      let first = document.get(limits, "primary_window")
      let second = document.get(limits, "secondary_window")
      let tail = window(second, [])
      p.Windows(window(first, tail))
    }
    p.Rejection(status, body, now) -> reject(status, body, now)
    p.QuotaSlot(300) -> p.Short
    p.QuotaSlot(10_080) -> p.Long
    _ -> responses.handle("codex", event)
  }
}
