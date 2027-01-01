import agent
import pank/document as d
import pank/tools

pub fn job_panel_keeps_commands_in_log_order_test() {
  let command = fn(number) {
    d.Obj([
      d.Field("number", d.Num(number)),
      d.Field("ref", d.Str("job://7/" <> d.decimal(number))),
      d.Field("command", d.Str("watch")),
      d.Field("elapsed", d.Num(1500)),
      d.Field("state", d.Obj([d.Field("kind", d.Str("running"))])),
    ])
  }
  let job = fn(commands) {
    d.Obj([
      d.Field("id", d.Num(7)),
      d.Field("active", d.Flag(True)),
      d.Field("commands", d.Arr(commands)),
    ])
  }
  let entries = fn(commands) {
    let data = d.Obj([d.Field("rows", d.Arr([job(commands)]))])
    let event = tools.JobPanel(data)
    let panel = agent.handle(event)
    d.array(panel, "entries")
  }
  case entries([command(1)]) {
    [single] -> {
      assert d.field(single, "label") == "#7"
    }
    _ -> panic as "Expected a single command"
  }
  case entries([command(1), command(2)]) {
    [first, second] -> {
      assert d.field(first, "path") == "job://7/1"
      assert d.field(second, "path") == "job://7/2"
      assert d.field(first, "label") == "#7.1"
      assert d.field(second, "label") == "#7.2"
      assert d.field(second, "status") == "Running (1.5s)"
      assert d.field(second, "command") == "watch"
      assert d.field(second, "confirm") == "Stop entire job 7?"
    }
    _ -> panic as "Expected both commands"
  }
}

fn notice(outcome, resuming, details) {
  let settlement =
    d.Obj([
      d.Field("id", d.Str("7")),
      d.Field("role", d.Str("worker")),
      d.Field("outcome", d.Str(outcome)),
      d.Field("resuming", d.Flag(resuming)),
      ..details
    ])
  let data =
    d.Obj([
      d.Field("settlement", settlement),
      d.Field("output", d.Str("Ready")),
    ])
  agent.handle(tools.WorkerNotice(data))
}

pub fn resuming_suppresses_completion_but_not_failure_test() {
  assert notice("completed", True, []) == d.Null
  let failure = [
    d.Field("error", d.Str("timed out")),
    d.Field("save", d.Obj([d.Field("Err", d.Str("disk full"))])),
    d.Field("cleanup", d.Obj([d.Field("Err", d.Str("busy"))])),
  ]
  let expected =
    "Subagent 7 (worker): Save failed: disk full. Cleanup failed: busy. failed: timed out"
  assert notice("failed", True, failure) == d.Str(expected)
}

fn report(head, staged) {
  let revision =
    d.Obj([
      d.Field("head", d.Str(head)),
      d.Field("staged", d.Str(staged)),
    ])
  notice("completed", False, [d.Field("revision", revision)])
}

pub fn report_requires_both_revisions_test() {
  let unverifiable = d.Str("Subagent 7 (worker): Ready\nReport unverifiable.")
  assert report("abc", "") == unverifiable
  assert report("", "def") == unverifiable
  let expected =
    "Subagent 7 (worker): Ready\nReported at HEAD abc, staged def. Check subagents_list before review."
  assert report("abc", "def") == d.Str(expected)
}

pub fn shutdown_reports_all_rejected_steering_in_order_test() {
  let messages = d.Arr([d.Str("review"), d.Str("retry")])
  let event = tools.WorkerShutdown("7", messages, "worker")
  let expected = "Subagent 7 (worker): Rejected steering: review; retry"
  assert agent.handle(event) == d.Str(expected)
}

pub fn shell_result_uses_exit_time_and_summary_over_raw_output_test() {
  let state =
    d.Obj([
      d.Field("kind", d.Str("exited")),
      d.Field("code", d.Num(1)),
      d.Field("millis", d.Num(61_000)),
    ])
  let command =
    d.Obj([
      d.Field("number", d.Num(1)),
      d.Field("command", d.Str("check")),
      d.Field("ref", d.Str("job://3/1")),
      d.Field("state", state),
      d.Field("elapsed", d.Num(92_000)),
      d.Field("summary", d.Str("1 failed")),
      d.Field("output", d.Str("full log")),
    ])
  let row = d.Obj([d.Field("commands", d.Arr([command]))])
  let expected = "1. Exited (1) (1m 1s) — check  [job://3/1]\n1 failed"
  assert agent.handle(tools.ShellResult(row)) == d.Str(expected)
}
