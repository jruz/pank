import pank/chat as c
import pank/list
import pank/modal as m
import pank/status as s

pub fn panel(mode: c.ToolMode) -> c.ToolPanel {
  c.ToolPanel(
    modal: m.tabbed(
      "Tools",
      [
        m.Tab("1 Main", mode == c.MainTools),
        m.Tab("2 Subagents", mode == c.SubagentTools),
      ],
      [m.Scroll, m.Fullscreen, m.Output, m.Close, m.Help],
    ),
    empty: "No tool calls yet",
    fill_height: True,
  )
}

fn icon(state: String) -> c.Node {
  let glyph = case state {
    "running" -> "● "
    "success" -> "✓ "
    "unknown" -> "○ "
    _ -> "✗ "
  }
  c.Target("tools." <> state, c.Text(glyph))
}

fn tool_row(
  state: String,
  label: String,
  detail: c.Node,
  elapsed: s.Optional(Int),
) -> c.Node {
  let command = case detail {
    c.Empty -> c.Empty
    c.Text("") -> c.Empty
    node -> c.Row([c.Text("  "), c.Target("tools.command", node)])
  }
  let duration = case elapsed {
    s.Present(ms) ->
      c.Target("tools.duration", c.Text("  " <> c.elapsed_label(ms)))
    s.Absent -> c.Empty
  }
  c.Row([icon(state), c.Target("tools.name", c.Text(label)), command, duration])
}

fn source_row(
  state: String,
  label: String,
  language: String,
  source: c.Snippet,
  elapsed: s.Optional(Int),
) -> c.Node {
  case source {
    c.SingleLine(code) ->
      tool_row(state, label, c.Highlight(language, code), elapsed)
    c.MultiLine(_, code) ->
      c.Column([
        tool_row(state, label, c.Empty, elapsed),
        c.Target("tools.command", c.Highlight(language, code)),
      ])
  }
}

type OpInfo {
  OpInfo(
    state: String,
    elapsed: s.Optional(Int),
    rejected: s.Optional(String),
    launch_failed: s.Optional(String),
  )
}

fn outcome_info(ms: Int, outcome: c.SettledOutcome) -> OpInfo {
  case outcome {
    c.OpSuccess -> OpInfo("success", s.Present(ms), s.Absent, s.Absent)
    c.OpError -> OpInfo("error", s.Present(ms), s.Absent, s.Absent)
    c.OpRejected(reason) ->
      OpInfo("error", s.Present(ms), s.Present(reason), s.Absent)
    c.OpLaunchFailed(reason) ->
      OpInfo("error", s.Present(ms), s.Absent, s.Present(reason))
  }
}

fn find_live_op(ops: List(c.IndexedLiveOp), target: Int) -> OpInfo {
  case ops {
    [] -> OpInfo("unknown", s.Absent, s.Absent, s.Absent)
    [c.IndexedLiveOp(index, op), ..rest] ->
      case index == target {
        True ->
          case op {
            c.OpRunning(ms) ->
              OpInfo("running", s.Present(ms), s.Absent, s.Absent)
            c.OpSettled(ms, outcome) -> outcome_info(ms, outcome)
          }
        False -> find_live_op(rest, target)
      }
  }
}

fn find_restored_op(ops: List(c.IndexedRestoredOp), target: Int) -> OpInfo {
  case ops {
    [] -> OpInfo("unknown", s.Absent, s.Absent, s.Absent)
    [c.IndexedRestoredOp(index, c.RestoredOp(ms, outcome)), ..rest] ->
      case index == target {
        True -> outcome_info(ms, outcome)
        False -> find_restored_op(rest, target)
      }
  }
}

fn op_info(status: c.CallStatus, index: Int) -> OpInfo {
  case status {
    c.Live(_, ops) -> find_live_op(ops, index)
    c.Restored(_, ops) -> find_restored_op(ops, index)
  }
}

fn has_ops(status: c.CallStatus) -> Bool {
  case status {
    c.Live(_, []) -> False
    c.Restored(_, []) -> False
    _ -> True
  }
}

fn status_state(status: c.CallStatus) -> String {
  case status {
    c.Live(c.CallRunning(_), _) -> "running"
    c.Live(c.CallSucceeded(_, _), _) -> "success"
    c.Live(c.CallFailed(_, _), _) -> "error"
    c.Restored(c.RestoredMissing, _) -> "unknown"
    c.Restored(c.RestoredUnreported(_, _), _) -> "unknown"
    c.Restored(c.RestoredSucceeded(_, _), _) -> "success"
    c.Restored(c.RestoredFailed(_, _), _) -> "error"
  }
}

fn status_elapsed(status: c.CallStatus) -> s.Optional(Int) {
  case status {
    c.Live(c.CallRunning(ms), _) -> s.Present(ms)
    c.Live(c.CallSucceeded(ms, _), _) -> s.Present(ms)
    c.Live(c.CallFailed(ms, _), _) -> s.Present(ms)
    c.Restored(c.RestoredMissing, _) -> s.Absent
    c.Restored(c.RestoredUnreported(ms, _), _) -> ms
    c.Restored(c.RestoredSucceeded(ms, _), _) -> ms
    c.Restored(c.RestoredFailed(ms, _), _) -> ms
  }
}

fn status_output(status: c.CallStatus) -> s.Optional(c.Snippet) {
  case status {
    c.Live(c.CallRunning(_), _) -> s.Absent
    c.Live(c.CallSucceeded(_, out), _) -> s.Present(out)
    c.Live(c.CallFailed(_, out), _) -> s.Present(out)
    c.Restored(c.RestoredMissing, _) -> s.Absent
    c.Restored(c.RestoredUnreported(_, out), _) -> s.Present(out)
    c.Restored(c.RestoredSucceeded(_, out), _) -> s.Present(out)
    c.Restored(c.RestoredFailed(_, out), _) -> s.Present(out)
  }
}

fn launch_rows(
  status: c.CallStatus,
  commands: List(c.LaunchCommand),
  index: Int,
  acc: List(c.Node),
) -> List(c.Node) {
  case commands {
    [] -> list.reverse(acc)
    [item, ..rest] -> {
      let info = op_info(status, index)
      let main = case item {
        c.LaunchTool(tool, query) ->
          source_row(info.state, tool, "text", query, info.elapsed)
        c.LaunchBash(command) ->
          source_row(info.state, "bash", "bash", command, info.elapsed)
      }
      let extra = case info.rejected, info.launch_failed {
        s.Present(reason), _ -> c.Style("error", c.Text(reason))
        s.Absent, s.Present(reason) ->
          c.Style("error", c.Text("Launch failed — " <> reason))
        s.Absent, s.Absent -> c.Empty
      }
      let row = c.Column([main, extra])
      launch_rows(status, rest, index + 1, [row, ..acc])
    }
  }
}

fn launch_card(
  label: String,
  status: c.CallStatus,
  commands: List(c.LaunchCommand),
) -> c.Node {
  let rows = launch_rows(status, commands, 0, [])
  let fallback = case
    status_output(status),
    has_ops(status),
    status_state(status)
  {
    s.Present(output), False, "error" ->
      c.Style("error", c.Text(c.full_text(output)))
    _, _, _ -> c.Empty
  }
  c.Column([c.Target("tools.name", c.Text(label)), c.Column(rows), fallback])
}

fn script_call(call: c.ScriptCall, expanded: Bool) -> c.Node {
  let info = case call.operation {
    c.OpRunning(ms) -> OpInfo("running", s.Present(ms), s.Absent, s.Absent)
    c.OpSettled(ms, outcome) -> outcome_info(ms, outcome)
  }
  let #(name, language, args) = case c.script_command(call) {
    c.LaunchTool(tool, query) -> #(tool, "json", query)
    c.LaunchBash(command) -> #("bash", "bash", command)
  }
  case expanded {
    False -> c.Row([icon(info.state), c.Target("tools.name", c.Text(name))])
    True -> source_row(info.state, name, language, args, info.elapsed)
  }
}

fn script_head(
  state: String,
  elapsed: s.Optional(Int),
  source: c.Snippet,
  calls: List(c.ScriptCall),
  expanded: Bool,
) -> c.Node {
  let head = tool_row(state, c.script_icon, c.Empty, elapsed)
  let rows = list.map(calls, fn(call) { script_call(call, expanded) })
  let code = case expanded {
    True ->
      c.Target("tools.command", c.Highlight("javascript", c.full_text(source)))
    False -> c.Empty
  }
  c.Column([head, code, c.Column(rows)])
}

fn delegation_card(
  label: String,
  kind: c.DelegationKind,
  role: s.Optional(String),
  phase: s.Optional(String),
  cwd: s.Optional(String),
  id: s.Optional(String),
  message: s.Optional(c.Snippet),
  raw: c.Snippet,
  status: c.CallStatus,
  expanded: Bool,
) -> c.Node {
  let state = status_state(status)
  let elapsed = status_elapsed(status)
  let detail = c.delegation_detail(kind, role, phase, cwd, id, raw)
  let msg = case message {
    s.Absent -> c.Empty
    s.Present(snippet) ->
      case expanded {
        True -> c.Text(c.full_text(snippet))
        False -> c.Text(c.first_line(snippet))
      }
  }
  let res = case status_output(status), state, expanded {
    s.Absent, _, _ -> c.Empty
    s.Present(out), "error", _ -> c.Style("error", c.Text(c.full_text(out)))
    s.Present(out), _, True -> c.Text(c.full_text(out))
    s.Present(out), _, False -> c.Style("muted", c.Text(c.first_line(out)))
  }
  c.Column([tool_row(state, label, c.Text(detail), elapsed), msg, res])
}

fn diff_rows(lines: List(c.EditLine)) -> List(c.Node) {
  case lines {
    [] -> []
    [line, ..rest] -> {
      let row = case line {
        c.Created(path) -> c.Target("tools.success", c.Text("+ " <> path))
        c.Deleted(path) -> c.Target("tools.error", c.Text("- " <> path))
        c.Updated(path) -> c.Style("accent", c.Text(path))
        c.Moved(source, destination) ->
          c.Style("accent", c.Text(source <> " → " <> destination))
        c.Added(n, value) ->
          c.Target(
            "tools.success",
            c.Text("+ " <> s.number(n) <> " │ " <> value),
          )
        c.Removed(n, value) ->
          c.Target("tools.error", c.Text("- " <> s.number(n) <> " │ " <> value))
        c.Truncated -> c.Style("muted", c.Text("… diff truncated"))
      }
      [row, ..diff_rows(rest)]
    }
  }
}

fn command_card(
  label: String,
  detail: c.CallDetail,
  status: c.CallStatus,
  expanded: Bool,
) -> c.Node {
  let state = status_state(status)
  let elapsed = status_elapsed(status)
  let head = case detail {
    c.BashCommand(command, _) ->
      source_row(state, label, "bash", command, elapsed)
    c.Script(source, calls) ->
      script_head(state, elapsed, source, calls, expanded)
    c.Edits(summary, _) -> {
      let text = c.full_text(summary)
      tool_row(state, label, c.Text(text), elapsed)
    }
    c.Generic(summary) -> {
      let text = c.full_text(summary)
      tool_row(state, label, c.Text(text), elapsed)
    }
    _ -> tool_row(state, label, c.Empty, elapsed)
  }
  let diff = case expanded, detail {
    True, c.Edits(_, lines) -> c.Column(diff_rows(lines))
    _, _ -> c.Empty
  }
  let result_block = case expanded, status_output(status), detail {
    True, s.Present(_), c.BashCommand(_, s.Present(shell)) -> {
      let exit = case shell.status {
        s.Present(code) -> code
        s.Absent -> "signal"
      }
      c.Column([
        c.Style("muted", c.Text("  ── Result")),
        c.Column([
          c.Text("  Exit " <> exit),
          c.Text(shell.stdout),
          c.Style("error", c.Text(shell.stderr)),
        ]),
      ])
    }
    True, s.Present(output), _ ->
      c.Column([
        c.Style("muted", c.Text("  ── Result")),
        c.Text(c.full_text(output)),
      ])
    _, _, _ -> c.Empty
  }
  c.Column([head, diff, result_block])
}

fn worker_state_label(state: c.WorkerState) -> String {
  case state {
    c.WorkerRunning -> "running"
    c.WorkerSettling -> "settling"
    c.WorkerReady -> "reported (check /subagents)"
    c.WorkerFailed -> "failed"
    c.WorkerSaveFailed -> "save failed"
    c.WorkerClosed -> "closed"
  }
}

fn worker_context(tokens: s.Optional(Int), budget: Int) -> c.Node {
  case tokens {
    s.Absent -> c.Empty
    s.Present(count) -> {
      let used_tenths = { count * 1000 + budget / 2 } / budget
      let remaining = case used_tenths >= 1000 {
        True -> 0
        False -> { 1000 - used_tenths + 5 } / 10
      }
      let role = case used_tenths {
        n if n >= 750 -> "error"
        n if n >= 500 -> "number"
        _ -> "string"
      }
      c.Style(
        role,
        c.Text("  Context: " <> s.number(remaining) <> "% remaining"),
      )
    }
  }
}

fn failure_line(label: String, message: s.Optional(String)) -> c.Node {
  case message {
    s.Present(text) -> c.Style("error", c.Text(label <> text))
    s.Absent -> c.Empty
  }
}

fn worker_card(worker: c.WorkerCard, expanded: Bool) -> c.Node {
  let context = worker_context(worker.tokens, worker.budget)
  let header =
    c.Row([
      c.Style("accent", c.Text(worker.role)),
      c.Text("  " <> worker_state_label(worker.state) <> "  " <> worker.model),
      context,
    ])
  let identity = case worker.session {
    s.Present(session) -> c.Text(session <> "  " <> worker.message)
    s.Absent -> c.Text(worker.id)
  }
  let cwd = case worker.cwd {
    s.Present(dir) -> c.Style("muted", c.Text(dir))
    s.Absent -> c.Empty
  }
  let details = case expanded {
    False -> c.Empty
    True -> {
      let assignment = case worker.session {
        s.Present(_) -> c.Empty
        s.Absent -> c.Text(worker.message)
      }
      let settlement = case worker.settlement {
        s.Absent -> c.Empty
        s.Present(info) ->
          c.Column([
            failure_line("Failed: ", info.error),
            failure_line("Save failed: ", info.save_error),
            failure_line("Cleanup failed: ", info.cleanup_error),
            c.Column(
              list.map(info.rejected, fn(item) {
                c.Style("error", c.Text("Rejected steering: " <> item))
              }),
            ),
          ])
      }
      c.Column([assignment, c.Text(worker.output), settlement])
    }
  }
  c.Column([header, identity, cwd, details])
}

fn card(item: c.ToolCardItem, expanded: Bool) -> c.Node {
  case item {
    c.NoticeCard(text) -> c.Column([c.Text(text), c.Text("")])
    c.WorkerItem(worker) -> worker_card(worker, expanded)
    c.CallCard(label, detail, status) -> {
      let inner = case detail {
        c.Delegation(kind, role, phase, cwd, id, message, raw) ->
          delegation_card(
            label,
            kind,
            role,
            phase,
            cwd,
            id,
            message,
            raw,
            status,
            expanded,
          )
        c.Launch(commands) -> launch_card(label, status, commands)
        _ -> command_card(label, detail, status, expanded)
      }
      c.Column([inner, c.Text("")])
    }
  }
}

pub fn render(data: c.ToolsSnapshot) -> c.ToolsOutput {
  c.ToolsOutput(
    panel: panel(data.mode),
    cards: list.map(data.items, fn(item) { card(item, data.expanded) }),
  )
}
