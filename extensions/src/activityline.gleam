import pank/chat as c
import pank/list
import pank/status as s

const activityline_seconds = 5

fn spinner_frame(index: Int) -> String {
  case index % 10 {
    0 -> "⠋"
    1 -> "⠙"
    2 -> "⠹"
    3 -> "⠸"
    4 -> "⠼"
    5 -> "⠴"
    6 -> "⠦"
    7 -> "⠧"
    8 -> "⠇"
    _ -> "⠏"
  }
}

fn icon(state: String) -> c.Node {
  let glyph = case state {
    "running" -> "● "
    "success" -> "✓ "
    "unknown" -> "○ "
    _ -> "✗ "
  }
  c.Target("activity.tool." <> state, c.Text(glyph))
}

fn any_op_running(ops: List(c.IndexedLiveOp)) -> Bool {
  case ops {
    [] -> False
    [c.IndexedLiveOp(_, c.OpRunning(_)), ..] -> True
    [_, ..rest] -> any_op_running(rest)
  }
}

fn any_op_error(ops: List(c.IndexedLiveOp)) -> Bool {
  case ops {
    [] -> False
    [c.IndexedLiveOp(_, c.OpSettled(_, c.OpSuccess)), ..rest] ->
      any_op_error(rest)
    [c.IndexedLiveOp(_, c.OpSettled(_, _)), ..] -> True
    [_, ..rest] -> any_op_error(rest)
  }
}

fn max_op_elapsed(
  ops: List(c.IndexedLiveOp),
  current: s.Optional(Int),
) -> s.Optional(Int) {
  case ops {
    [] -> current
    [c.IndexedLiveOp(_, op), ..rest] -> {
      let ms = case op {
        c.OpRunning(time) -> time
        c.OpSettled(time, _) -> time
      }
      let next = case current {
        s.Absent -> s.Present(ms)
        s.Present(best) if ms > best -> s.Present(ms)
        s.Present(best) -> s.Present(best)
      }
      max_op_elapsed(rest, next)
    }
  }
}

fn call_state_name(call: c.LiveCall) -> String {
  let base = case call.state {
    c.CallRunning(_) -> "running"
    c.CallSucceeded(_, _) -> "success"
    c.CallFailed(_, _) -> "error"
  }
  let running = base == "running" || any_op_running(call.operations)
  let failed = base == "error" || any_op_error(call.operations)
  case running, failed, call.detail, call.operations {
    True, _, _, _ -> "running"
    False, True, _, _ -> "error"
    False, False, c.Launch(_), [] -> "unknown"
    False, False, _, _ -> base
  }
}

fn call_elapsed(call: c.LiveCall) -> s.Optional(Int) {
  case call.detail {
    c.Launch(_) -> max_op_elapsed(call.operations, s.Absent)
    _ ->
      case call.state {
        c.CallRunning(ms) -> s.Present(ms)
        c.CallSucceeded(ms, _) -> s.Present(ms)
        c.CallFailed(ms, _) -> s.Present(ms)
      }
  }
}

fn script_preview(call: c.ScriptCall) -> c.Node {
  let state = case call.operation {
    c.OpRunning(_) -> "running"
    c.OpSettled(_, c.OpSuccess) -> "success"
    c.OpSettled(_, _) -> "error"
  }
  let command = case c.script_command(call) {
    c.LaunchTool(name, _) -> c.Text(name)
    c.LaunchBash(source) ->
      c.Row([c.Text("bash  "), c.Highlight("bash", c.first_line(source))])
  }
  c.Row([icon(state), command, c.Text("  ")])
}

fn call_source(call: c.LiveCall) -> c.Node {
  case call.detail {
    c.Delegation(kind, role, phase, cwd, id, message, raw) -> {
      let head = c.delegation_detail(kind, role, phase, cwd, id, raw)
      let tail = case message {
        s.Present(text) -> "  " <> c.first_line(text)
        s.Absent -> ""
      }
      c.Highlight("text", head <> tail)
    }
    c.Launch([c.LaunchTool(tool, _), ..]) -> c.Highlight("text", tool)
    c.Launch([c.LaunchBash(command), ..]) ->
      c.Highlight("bash", c.first_line(command))
    c.Launch([]) -> c.Highlight("text", "")
    c.BashCommand(command, _) -> c.Highlight("bash", c.first_line(command))
    c.Script(_, calls) -> c.Row(list.map(calls, script_preview))
    c.Edits(summary, _) -> c.Highlight("text", c.first_line(summary))
    c.Generic(summary) -> c.Highlight("text", c.first_line(summary))
  }
}

fn more_commands(detail: c.CallDetail) -> String {
  let count = case detail {
    c.Launch(commands) -> s.size(commands)
    _ -> 0
  }
  case count > 1 {
    True -> "  +" <> s.number(count - 1)
    False -> ""
  }
}

fn call_row(call: c.LiveCall) -> c.Node {
  let state = call_state_name(call)
  let source = call_source(call)
  let label = case call.detail {
    c.Script(_, _) -> c.script_icon
    _ -> call.label
  }
  let more = more_commands(call.detail)
  let duration = case call_elapsed(call) {
    s.Present(ms) ->
      c.Target("activity.tool.duration", c.Text("  " <> c.elapsed_label(ms)))
    s.Absent -> c.Empty
  }
  let extra = case more {
    "" -> c.Empty
    _ -> c.Style("muted", c.Text(more))
  }
  let detail =
    c.Row([
      c.Text("  "),
      c.Target("activity.tool.command", c.Row([c.Fit("…", source), extra])),
    ])
  c.Row([
    icon(state),
    c.Target("activity.tool.name", c.Text(label)),
    detail,
    duration,
  ])
}

fn retry_reason(retry: c.Retry) -> String {
  case retry.status, retry.failure {
    s.Present(429), _ -> "Rate limited"
    s.Present(408), _ -> "Request timed out"
    _, "timeout" -> "Request timed out"
    s.Present(code), _ -> "Provider error HTTP " <> s.number(code)
    s.Absent, "dns" -> "Provider not found"
    s.Absent, _ -> "Connection lost"
  }
}

fn retry_text(retry: c.Retry) -> String {
  let timing = case retry.seconds {
    0 -> "retrying now"
    n -> "retrying in " <> c.elapsed_label(n * 1000)
  }
  retry_reason(retry)
  <> ", "
  <> timing
  <> " ("
  <> s.number(retry.attempt)
  <> "/"
  <> s.number(retry.limit)
  <> ")"
}

fn pause_moment(now: c.Moment, until: c.Moment) -> String {
  let day = case now.date == until.date {
    True -> ""
    False -> until.weekday <> " " <> until.day <> " " <> until.month <> " "
  }
  day <> "at " <> until.time
}

fn pause_text(pause: c.Pause) -> String {
  pause.provider
  <> " usage limit reached, resuming "
  <> pause_moment(pause.now, pause.until)
}

fn pause_rows(pauses: List(c.Pause)) -> List(c.Node) {
  case pauses {
    [] -> []
    [pause, ..rest] -> {
      let text = pause_text(pause)
      let row = delay_row(pause.agent, text)
      let tail = pause_rows(rest)
      case pause.agent {
        s.Present(_) -> [row, ..tail]
        s.Absent -> {
          let keys = "Esc cancel · Ctrl+P switch · Send to retry"
          [row, delay_row(s.Absent, keys), ..tail]
        }
      }
    }
  }
}

fn delay_row(agent: s.Optional(String), message: String) -> c.Node {
  let prefix = case agent {
    s.Present(name) ->
      c.Row([c.Target("activity.agent", c.Text(name)), c.Text("  ")])
    s.Absent -> c.Empty
  }
  c.Row([prefix, c.Target("activity.retry", c.Text(message))])
}

fn activity_row(
  session: c.SessionActivity,
  call: s.Optional(c.LiveCall),
) -> c.Node {
  let #(reasoning, spinner) = case session {
    c.Idle -> #(False, c.Empty)
    c.Streaming(active, s.Present(frame)) -> #(
      active,
      c.Row([
        c.Target("activity.spinner", c.Text(spinner_frame(frame))),
        c.Text(" "),
      ]),
    )
    c.Streaming(active, s.Absent) -> #(active, c.Empty)
  }
  let body = case call, reasoning {
    s.Absent, True -> c.Target("activity.reasoning", c.Text("Reasoning"))
    s.Absent, False -> c.Text("")
    s.Present(active), _ ->
      case active.agent {
        s.Present(name) ->
          c.Row([
            c.Target("activity.agent", c.Text(name)),
            c.Text("  "),
            call_row(active),
          ])
        s.Absent -> call_row(active)
      }
  }
  c.Row([spinner, body])
}

pub fn render(data: c.ActivitySnapshot) -> c.ActivityOutput {
  let linger = case data.session {
    c.Streaming(True, _) -> 0
    _ -> activityline_seconds
  }
  let pauses = pause_rows(data.pauses)
  let retries =
    list.map(data.retries, fn(r) {
      let text = retry_text(r)
      delay_row(r.agent, text)
    })
  let delays = list.append(pauses, retries)
  let rows = case delays, data.call {
    [], _ -> [activity_row(data.session, data.call)]
    _, s.Present(_) ->
      list.append(delays, [activity_row(data.session, data.call)])
    _, s.Absent -> delays
  }
  c.ActivityOutput(linger_seconds: linger, rows: rows)
}
