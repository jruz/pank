import agent
import context
import pank/context as c
import pank/document as d
import pank/tools as t

pub fn background_roles_have_input_and_no_wait_test() {
  let roles = t.Roles(d.Arr([d.Str("background")]))
  assert agent.handle(roles)
    == d.Arr([
      d.Str("background_start"),
      d.Str("background_list"),
      d.Str("background_status"),
      d.Str("background_stop"),
      d.Str("background_input"),
    ])
}

pub fn interactive_wakeup_does_not_repeat_output_test() {
  let event = t.Alert("interactive", "job://2/3", "untrusted output")
  assert agent.handle(event)
    == d.Obj([
      d.Field(
        "model",
        d.Str(
          "job://2/3 has fresh interactive output. Inspect background_status before using background_input. Never answer credential prompts.",
        ),
      ),
    ])
}

pub fn partial_failure_does_not_signal_completion_test() {
  let event = t.Alert("failure", "job://2/3", "")
  assert agent.handle(event)
    == d.Obj([
      d.Field(
        "model",
        d.Str(
          "job://2/3 failed. Other commands are still running. You will be notified when the job finishes.",
        ),
      ),
    ])
}

pub fn command_alerts_are_model_only_test() {
  let event = t.Alert("ready", "job://2/3", "ready")
  assert agent.handle(event)
    == d.Obj([d.Field("model", d.Str("job://2/3 ready: ready"))])
}

pub fn completion_displays_status_without_report_test() {
  let row = d.Obj([d.Field("id", d.Num(2)), d.Field("commands", d.Arr([]))])
  let delivery = agent.handle(t.JobComplete(row, "single"))
  assert d.field(delivery, "ui") == "Background job 2 finished"
  assert d.field(delivery, "model") != d.field(delivery, "ui")
}

pub fn spawn_reports_only_status_test() {
  let args = d.Obj([d.Field("role", d.Str("worker"))])
  let event = t.ResultOf("subagents_spawn", args, d.Str("abc"))
  assert agent.handle(event) == d.Str("Subagent abc (worker) started.")
}

pub fn session_workflow_test() {
  assert context.decide(c.Workflow("sessions", False, False)) == c.Pick
  assert context.decide(c.Workflow("resume", False, False)) == c.Resume
  assert context.decide(c.Reopened) == c.Compact
}
