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
    == d.Str(
      "job://2/3 has fresh interactive output. Inspect background_status before using background_input. Never answer credential prompts.",
    )
}

pub fn partial_failure_does_not_signal_completion_test() {
  let event = t.Alert("failure", "job://2/3", "")
  assert agent.handle(event)
    == d.Str(
      "job://2/3 failed. Other commands are still running. You will be notified when the job finishes.",
    )
}

pub fn spawn_confirms_automatic_resumption_test() {
  let args = d.Obj([d.Field("role", d.Str("worker"))])
  let event = t.ResultOf("subagents_spawn", args, d.Str("abc"))
  assert agent.handle(event)
    == d.Str(
      "Subagent abc (worker) started.\nPank resumes you when the subagent finishes or fails. Continue other work or end your turn. Do not sleep or poll.",
    )
}

pub fn session_workflow_test() {
  assert context.decide(c.Workflow("sessions", False, False)) == c.Pick
  assert context.decide(c.Workflow("resume", False, False)) == c.Resume
  assert context.decide(c.Reopened) == c.Compact
}
