import pank/document as d
import pank/list
import pank/modal as m
import pank/tools as t

const blocked =
  "(?i)pass[ _-]?(?:word|phrase|code|wd)|credential|secret|token|(?:api|access|private|security|recovery)[ _-]?key|one[ -]?time|(?:verification|security|recovery|auth(?:entication)?|backup)[ _-]?code|user[ _-]?name|\\b(?:login|pin|otp|2fa|mfa|totp)\\b"

const errors =
  "(?i)error(?:\\[E[0-9]+\\]| TS[0-9]+|:| )|warning:|--> |panicked at|assertion|expected:|received:|^ *(?:left|right):|^ *[0-9]+[)] .*:[0-9]+|^ *[❯›]|FAIL(?:ED|URE)?\\b|[✘×]|spec\\.[jt]s:|test\\.[jt]s:|fatal:|CONFLICT|rejected|could not apply|builder for|failed to build|last [0-9]+ log lines|trace:"

const resume_guidance =
  "Continue other work or end your turn. Do not sleep or poll."

pub fn handle(event: t.Event) -> d.Json {
  case event {
    t.Phase(label) -> d.Str("Phase " <> label)
    t.Assignment(scope, verification) -> {
      let checks = case verification {
        "" -> ""
        commands -> "\n\nVerification commands (not run):\n" <> commands
      }
      d.Str(
        scope
        <> "\n\nKeep this original scope even if PLAN.md is renumbered. Do not select work by the old number."
        <> checks,
      )
    }
    t.Instructions(_, prompt) ->
      d.Str(
        "Never display credentials.\nCompacting context or changing turn selection invalidates the cached prefix from the first change. Prefer appending normally; check context_status before using context_refresh when accumulated tool history is no longer useful.\n\n"
        <> prompt,
      )
    t.Schedule(0, _) -> d.Str("steer")
    t.Schedule(_, _) -> d.Str("first")
    t.Round(0, 0) -> d.Str("finish")
    t.Round(_, _) -> d.Str("continue")
    t.Roles(d.Arr(names)) -> d.Arr(expand(names))
    t.Delegation(roles) -> delegation(roles, 16_000)
    t.Delegate(name, args) -> request(name, args)
    t.ResultOf(name, args, result) -> response(name, args, result)
    t.WorkerShutdown(id, messages, role) -> {
      let items = d.items(messages)
      d.Str(
        "Subagent "
        <> id
        <> " ("
        <> role
        <> "): Rejected steering: "
        <> strings(items, "; "),
      )
    }
    t.WorkerFailure(data) -> failure(data)
    t.WorkerNotice(data) -> notice(data)
    t.JobRequest(args, _) -> args
    t.JobNotice(report) -> d.Str(report)
    t.Timeout -> d.Num(60)
    t.JobCommand(route, args) -> command(route, args)
    t.JobComplete(row, _) -> {
      let text = d.Str(job(row, "notice"))
      d.Obj([d.Field("model", text), d.Field("ui", text)])
    }
    t.Delivery(mode) -> d.Flag(mode != "report")
    t.JobFeedback(data) -> d.Str(feedback(data))
    t.ShellResult(row) -> {
      let items = d.array(row, "commands")
      d.Str(lines(items, "shell"))
    }
    t.Alert("interactive", reference, _) ->
      d.Str(
        reference
        <> " has fresh interactive output. Inspect background_status before using background_input. Never answer credential prompts.",
      )
    t.Alert("failure", reference, _) ->
      d.Str(
        reference
        <> " failed. Other commands are still running. You will be notified when the job finishes.",
      )
    t.Alert(kind, reference, line) ->
      d.Str(reference <> " " <> kind <> ": " <> line)
    t.SummaryRules ->
      d.Obj([
        d.Field("context", d.Num(2)),
        d.Field("diagnostics", d.Str(errors)),
        d.Field("passed", d.Str("(^test .* \\.\\.\\. ok$|^ *[✓✔])")),
        d.Field(
          "totals",
          d.Str("(?i)test result:|[0-9]+ (passed|failed|skipped)"),
        ),
      ])
    t.Summary(sample) -> d.Str(summary(sample))
    t.LogReference(path) ->
      case path {
        "job://" <> _ -> d.Str(path)
        _ -> d.Str("job://" <> path)
      }
    t.LogErrors -> d.Str(errors)
    t.JobKey(key) ->
      d.Str(case key {
        "Enter" -> "open"
        "x" -> "stop"
        "y" -> "confirm"
        _ -> log_key(key, False)
      })
    t.JobPanel(data) -> {
      let rows = d.array(data, "rows")
      let controls = case rows {
        [] -> [m.Fullscreen, m.Close]
        _ -> [m.Select, m.Fullscreen, m.ViewLog, m.StopJob, m.Close]
      }
      let view = m.view("Background jobs", controls)
      let confirmation = m.controls([m.ConfirmStop, m.Cancel])
      d.Obj([
        d.Field("empty", d.Str("No background jobs.")),
        d.Field("modal", modal(view)),
        d.Field("confirmation", hints(confirmation)),
        d.Field("entries", d.Arr(entries(rows, []))),
      ])
    }
    t.LogKey(key, editing) -> d.Str(log_key(key, editing))
    t.LogHeading(path, cursor, editing, query, message) -> {
      let position = case cursor {
        "" -> "  FOLLOW"
        _ -> "  line " <> cursor
      }
      let help = case editing {
        True -> [m.Find, m.Cancel]
        False -> [
          m.Search,
          m.Match,
          m.ErrorMatch,
          m.Follow,
          m.Fullscreen,
          m.Copy,
          m.Back,
        ]
      }
      let title = case editing {
        True -> "/" <> query <> "▏"
        False -> path <> position
      }
      let view = m.view(title <> "  " <> message, help)
      modal(view)
    }
    _ -> d.Null
  }
}

fn strings(items: List(d.Json), sep: String) -> String {
  case items {
    [] -> ""
    [x] -> d.string(x)
    [x, ..rest] -> d.string(x) <> sep <> strings(rest, sep)
  }
}

fn expand(names: List(d.Json)) -> List(d.Json) {
  case names {
    [] -> []
    [d.Str("background"), ..rest] -> [
      d.Str("background_start"),
      d.Str("background_list"),
      d.Str("background_status"),
      d.Str("background_stop"),
      d.Str("background_input"),
      ..expand(rest)
    ]
    [name, ..rest] -> [name, ..expand(rest)]
  }
}

fn tool(
  name: String,
  description: String,
  fields: List(d.Field),
  required: List(d.Json),
) -> d.Json {
  let parameters =
    d.Obj([
      d.Field("type", d.Str("object")),
      d.Field("properties", d.Obj(fields)),
      d.Field("required", d.Arr(required)),
      d.Field("additionalProperties", d.Flag(False)),
    ])
  d.Obj([
    d.Field("type", d.Str("function")),
    d.Field("strict", d.Flag(False)),
    d.Field("name", d.Str(name)),
    d.Field("description", d.Str(description)),
    d.Field("parameters", parameters),
  ])
}

fn delegation(roles: d.Json, limit: Int) -> d.Json {
  let id =
    d.Field(
      "id",
      d.Parsed(
        "{\"type\":\"string\",\"format\":\"uuid\",\"description\":\"Subagent session UUID\"}",
      ),
    )
  let phase =
    d.Field(
      "phase",
      d.Parsed(
        "{\"anyOf\":[{\"type\":\"integer\",\"minimum\":1},{\"type\":\"string\",\"pattern\":\"^[1-9][0-9]*([.][1-9][0-9]*)?$\"}],\"description\":\"PLAN.md phase. Use 2 or a quoted parallel phase like 2.2 or 2.10.\"}",
      ),
    )
  let cwd =
    d.Field(
      "cwd",
      d.Parsed(
        "{\"type\":\"string\",\"minLength\":1,\"description\":\"Working directory, absolute or relative to the parent workspace. Omit to use the parent workspace.\"}",
      ),
    )
  let role =
    d.Field(
      "role",
      d.Obj([d.Field("type", d.Str("string")), d.Field("enum", roles)]),
    )
  let verification =
    d.Field(
      "verification",
      d.Parsed(
        "{\"type\":\"array\",\"items\":{\"type\":\"string\",\"minLength\":1},\"description\":\"Verification commands to supply as text, replacing .pank/verification.json in the worker workspace.\"}",
      ),
    )
  let spawn =
    tool(
      "subagents_spawn",
      "Spawn a subagent for a PLAN.md phase in its working directory.\nReturns its session UUID, also the stable assignment ID.\nPank resumes you automatically on completion or failure, even after you end your turn.",
      [cwd, phase, role, verification],
      [d.Str("phase"), d.Str("role")],
    )
  let roster =
    tool(
      "subagents_list",
      "List current subagents with their session UUIDs, roles, states and working directories.",
      [],
      [],
    )
  let message =
    d.Field(
      "message",
      d.Obj([
        d.Field("type", d.Str("string")),
        d.Field("minLength", d.Num(1)),
        d.Field("maxLength", d.Num(limit)),
      ]),
    )
  let steer =
    tool(
      "subagents_steer",
      "Send a message to a subagent in the same session.",
      [id, message],
      [d.Str("id"), d.Str("message")],
    )
  let close =
    tool(
      "subagents_terminate",
      "Terminate a subagent and stop its background jobs.\nThe subagent is removed from the roster and cannot be resumed or steered.\nSaved messages and tool calls remain readable with the session UUID.",
      [id],
      [d.Str("id")],
    )
  d.Obj([
    d.Field("limit", d.Num(limit)),
    d.Field("tools", d.Arr([spawn, roster, steer, close])),
  ])
}

fn size(fields: List(d.Field)) -> Int {
  case fields {
    [] -> 0
    [_, ..rest] -> 1 + size(rest)
  }
}

fn arity(args: d.Json) -> Int {
  case args {
    d.Obj(fields) -> size(fields)
    _ -> -1
  }
}

fn request(name: String, args: d.Json) -> d.Json {
  let id = d.Field("id", d.get(args, "id"))
  case name, arity(args) {
    "subagents_spawn", n -> {
      let #(cwd, paths) = case d.get(args, "cwd") {
        d.Null -> #(d.Str("."), 0)
        path -> #(path, 1)
      }
      let checks = case d.get(args, "verification") {
        d.Null -> []
        commands -> [d.Field("verification", commands)]
      }
      case n == 2 + paths + size(checks) {
        True ->
          d.Obj([
            d.Field("action", d.Str("spawn")),
            d.Field("role", d.get(args, "role")),
            d.Field("phase", d.get(args, "phase")),
            d.Field("cwd", cwd),
            ..checks
          ])
        False -> d.Null
      }
    }
    "subagents_list", 0 -> d.Obj([d.Field("action", d.Str("list"))])
    "subagents_steer", 2 ->
      d.Obj([
        d.Field("action", d.Str("steer")),
        id,
        d.Field("message", d.get(args, "message")),
      ])
    "subagents_terminate", 1 -> d.Obj([d.Field("action", d.Str("close")), id])
    _, _ -> d.Null
  }
}

fn response(name: String, args: d.Json, result: d.Json) -> d.Json {
  case name {
    "subagents_list" ->
      case d.items(result) {
        [] -> d.Str("No subagents.")
        rows -> d.Str(roster(rows))
      }
    "subagents_spawn" ->
      d.Str(
        "Subagent "
        <> d.string(result)
        <> " ("
        <> d.field(args, "role")
        <> ") started.\nPank resumes you when the subagent finishes or fails. "
        <> resume_guidance,
      )
    "subagents_steer" ->
      d.Str("Message queued for subagent " <> d.string(result) <> ".")
    "subagents_terminate" ->
      d.Str("Subagent " <> d.string(result) <> " terminated.")
    _ -> d.Null
  }
}

fn roster(rows: List(d.Json)) -> String {
  case rows {
    [] -> ""
    [row, ..rest] -> {
      let label = case d.field(row, "state") {
        "ready" ->
          case d.get(row, "matches") {
            d.Flag(True) -> "Report current"
            d.Flag(False) -> "Report stale"
            _ -> "Report unverifiable"
          }
        "running" -> "Running"
        "settling" -> "Finishing"
        _ -> "Failed"
      }
      let tail = case rest {
        [] -> ""
        _ -> "\n\n" <> roster(rest)
      }
      d.field(row, "session")
      <> " ("
      <> d.field(row, "role")
      <> ") — "
      <> label
      <> "\ncwd: "
      <> d.field(row, "cwd")
      <> "\nAssignment: "
      <> d.field(row, "message")
      <> tail
    }
  }
}

fn failure(data: d.Json) -> d.Json {
  let error = d.get(data, "failure")
  let label = case d.field(error, "kind") {
    "notice" -> "agent.gleam: worker-notice: "
    "shutdown" -> "agent.gleam: worker-shutdown: "
    _ -> "Notification task failed: "
  }
  d.Str(
    "Subagent "
    <> d.field(data, "id")
    <> ": "
    <> label
    <> d.field(error, "reason"),
  )
}

fn problem(data: d.Json, key: String, label: String) -> String {
  case d.child(data, key, "Err") {
    d.Str(reason) -> label <> reason <> ". "
    _ -> ""
  }
}

fn observation(row: d.Json) -> String {
  let revision = d.get(row, "revision")
  case d.get(revision, "head"), d.get(revision, "staged") {
    d.Str(head), d.Str(staged) if head != "" && staged != "" ->
      "\nReported at HEAD "
      <> head
      <> ", staged "
      <> staged
      <> ". Check subagents_list before review."
    _, _ -> "\nReport unverifiable."
  }
}

fn notice(data: d.Json) -> d.Json {
  let row = d.get(data, "settlement")
  case d.get(row, "resuming"), d.field(row, "outcome") {
    d.Flag(True), "completed" -> d.Null
    _, state -> {
      let output = case state {
        "failed" -> "failed: " <> d.field(row, "error")
        _ -> d.field(data, "output") <> observation(row)
      }
      d.Str(
        "Subagent "
        <> d.field(row, "id")
        <> " ("
        <> d.field(row, "role")
        <> "): "
        <> problem(row, "save", "Save failed: ")
        <> problem(row, "cleanup", "Cleanup failed: ")
        <> output,
      )
    }
  }
}

fn message(text: String) -> d.Json {
  d.Obj([d.Field("op", d.Str("notice")), d.Field("text", d.Str(text))])
}

fn target(op: String, id: d.Json) -> d.Json {
  case id {
    d.Num(n) if n > 0 -> d.Obj([d.Field("op", d.Str(op)), d.Field("id", id)])
    _ -> message("Expected a positive job ID")
  }
}

fn command(route: String, args: d.Json) -> d.Json {
  case route, arity(args) {
    "background_input", 3 ->
      d.Obj([
        d.Field("op", d.Str("input")),
        d.Field("id", d.get(args, "id")),
        d.Field("number", d.get(args, "number")),
        d.Field("line", d.get(args, "line")),
        d.Field("blocked", d.Str(blocked)),
      ])
    "jobs", _ -> message("Background jobs")
    "background_list", 0 ->
      d.Obj([
        d.Field("op", d.Str("snapshot")),
        d.Field("include_completed", d.Flag(False)),
      ])
    "background_list", 1 ->
      d.Obj([
        d.Field("op", d.Str("snapshot")),
        d.Field("include_completed", d.get(args, "include_completed")),
      ])
    "background_status", 1 -> {
      let id = d.get(args, "id")
      target("inspect", id)
    }
    "background_stop", 1 -> {
      let id = d.get(args, "id")
      target("cancel", id)
    }
    "background_start", n if n == 1 || n == 2 ->
      d.Obj([
        d.Field("op", d.Str("launch")),
        d.Field("interval_ms", d.Num(5000)),
        d.Field("request", args),
        d.Field("mode", d.Str("report")),
      ])
    _, _ -> message("Invalid background arguments")
  }
}

fn duration(value: d.Json) -> String {
  case value {
    d.Num(ms) -> {
      let seconds = ms / 1000
      let minutes = seconds / 60
      let tenths = { ms + 50 } / 100
      case seconds < 60 {
        True -> d.decimal(tenths / 10) <> "." <> d.decimal(tenths % 10) <> "s"
        False -> {
          let hours = case minutes {
            n if n < 60 -> ""
            _ -> d.decimal(minutes / 60) <> "h "
          }
          hours
          <> d.decimal(minutes % 60)
          <> "m "
          <> d.decimal(seconds % 60)
          <> "s"
        }
      }
    }
    _ -> "--"
  }
}

fn line(item: d.Json, view: String) -> String {
  let state = d.get(item, "state")
  let kind = d.field(state, "kind")
  let label = case kind {
    "running" ->
      case view {
        "launch" -> "Started"
        _ -> "Running"
      }
    "stopped" -> "Stopped"
    "launch_failed" -> "Launch failed"
    "failed" -> d.field(state, "reason")
    "interrupted" -> "Interrupted (" <> d.field(state, "signal") <> ")"
    "exited" ->
      "Exited ("
      <> d.field(state, "code")
      <> ") ("
      <> {
        let time = d.get(state, "millis")
        duration(time)
      }
      <> ")"
    _ -> "Unknown"
  }
  let output = case view, kind, d.get(item, "summary") {
    "list", _, _ -> ""
    _, "launch_failed", _ -> d.field(state, "reason")
    _, _, d.Str(text) -> text
    _, _, _ -> d.field(item, "output")
  }
  let elapsed = case view, kind {
    "launch", _ | _, "exited" -> ""
    _, _ ->
      " ("
      <> {
        let time = d.get(item, "elapsed")
        duration(time)
      }
      <> ")"
  }
  let body = case output {
    "" -> ""
    _ -> "\n" <> output
  }
  case view {
    "panel" -> label <> elapsed
    "compact" -> label
    _ ->
      d.field(item, "number")
      <> ". "
      <> label
      <> " — "
      <> d.field(item, "command")
      <> "  ["
      <> d.field(item, "ref")
      <> "]"
      <> elapsed
      <> body
  }
}

fn modal(view: m.Modal) {
  d.Obj([
    d.Field("title", d.Str(view.title)),
    d.Field("separator", d.Str(view.separator)),
    d.Field(
      "tabs",
      d.Arr(
        list.map(view.tabs, fn(tab) {
          d.Arr([d.Str(tab.label), d.Flag(tab.active)])
        }),
      ),
    ),
    d.Field("controls", hints(view.controls)),
  ])
}

fn hints(actions: List(m.Hint)) {
  d.Arr(
    list.map(actions, fn(hint) { d.Arr([d.Str(hint.key), d.Str(hint.label)]) }),
  )
}

fn entries(rows, acc) {
  case rows {
    [] -> list.reverse(acc)
    [job, ..rest] -> {
      let commands = d.array(job, "commands")
      let next = command_entries(job, commands, list.length(commands) > 1, acc)
      entries(rest, next)
    }
  }
}

fn command_entries(job, commands, multiple, acc) {
  case commands {
    [] -> acc
    [item, ..rest] -> {
      let id = d.field(job, "id")
      let label = case multiple {
        True -> "#" <> id <> "." <> d.field(item, "number")
        False -> "#" <> id
      }
      let entry =
        d.Obj([
          d.Field("path", d.get(item, "ref")),
          d.Field("label", d.Str(label)),
          d.Field("command", d.get(item, "command")),
          d.Field("status", d.Str(line(item, "panel"))),
          d.Field("compact", d.Str(line(item, "compact"))),
          d.Field("active", d.get(job, "active")),
          d.Field("confirm", d.Str("Stop entire job " <> id <> "?")),
          d.Field("stopping", d.Str("Stopping job " <> id)),
          d.Field("finished", d.Str("Job " <> id <> " already finished")),
        ])
      command_entries(job, rest, multiple, [entry, ..acc])
    }
  }
}

fn lines(items: List(d.Json), view: String) -> String {
  case items {
    [] -> ""
    [x] -> line(x, view)
    [x, ..rest] -> line(x, view) <> "\n" <> lines(rest, view)
  }
}

fn job(row: d.Json, view: String) -> String {
  let heading = case view, d.get(row, "active") {
    "list", _ -> "\n"
    "launch", _ -> "\n\n"
    _, d.Flag(True) -> " running\n\n"
    _, _ -> " finished\n\n"
  }
  let commands = d.array(row, "commands")
  let failures = case view, commands, d.array(row, "failures") {
    "list", _, _ | "launch", _, _ -> ""
    _, [_, _, ..], [_, ..] as items -> strings(items, "\n") <> "\n\n"
    _, _, _ -> ""
  }
  "Background job "
  <> d.field(row, "id")
  <> heading
  <> failures
  <> lines(commands, view)
}

fn jobs(rows: List(d.Json)) -> String {
  case rows {
    [] -> ""
    [row] -> job(row, "list")
    [row, ..rest] -> job(row, "list") <> "\n\n" <> jobs(rest)
  }
}

fn feedback(data: d.Json) -> String {
  case data {
    d.Obj([d.Field("sent", id), ..]) ->
      "Sent one line to job://"
      <> d.string(id)
      <> "/"
      <> d.field(data, "number")
    d.Obj([d.Field("missing", id)]) ->
      "unknown background job: " <> d.string(id)
    d.Obj([d.Field("stopping", id)]) ->
      "background job already stopping: " <> d.string(id)
    d.Obj([d.Field("stopped", id)]) -> "Stopped background job " <> d.string(id)
    d.Obj([d.Field("empty", _)]) -> "Expected at least one command"
    d.Obj([d.Field("bytes", n)]) ->
      "Command must be 1-" <> d.string(n) <> " bytes"
    d.Obj([d.Field("status", row)]) -> job(row, "status")
    _ ->
      case d.get(data, "launch"), d.get(data, "sent"), d.array(data, "rows") {
        d.Obj(_) as row, _, _ -> {
          let rejected = case d.array(data, "rejected") {
            [] -> ""
            xs -> "\n" <> strings(xs, "\n")
          }
          job(row, "launch")
          <> rejected
          <> "\n\nPank resumes you when the job finishes, a command fails or interactive output needs attention. "
          <> resume_guidance
        }
        _, d.Num(id), _ ->
          "Sent one line to job://"
          <> d.decimal(id)
          <> "/"
          <> d.field(data, "number")
        _, _, [] ->
          case d.get(data, "include_completed") {
            d.Flag(True) -> "No background jobs."
            _ -> "No active background jobs."
          }
        _, _, rows -> jobs(rows)
      }
  }
}

fn summary(data: d.Json) -> String {
  let body = case d.get(data, "size"), d.get(data, "passed") {
    d.Num(n), _ if n <= 2048 -> d.field(data, "head")
    _, d.Num(0) ->
      d.field(data, "preview")
      <> "\n…\n"
      <> d.field(data, "counts")
      <> d.field(data, "errors")
      <> "…\n"
      <> d.field(data, "tail")
    _, n ->
      d.string(n)
      <> " passing tests\n"
      <> d.field(data, "counts")
      <> d.field(data, "errors")
  }
  d.field(data, "gap") <> body
}

fn log_key(key: String, editing: Bool) -> String {
  case editing, key {
    True, "Esc" -> "cancel"
    True, "Enter" -> "find"
    True, "Backspace" -> "delete"
    True, _ -> "insert"
    False, "q" | False, "Esc" -> "close"
    False, " " -> "follow"
    False, "/" -> "search"
    False, "n" -> "find"
    False, "N" -> "previous"
    False, "e" -> "error"
    False, "E" -> "prior-error"
    False, "y" -> "copy"
    _, _ -> "ignore"
  }
}
