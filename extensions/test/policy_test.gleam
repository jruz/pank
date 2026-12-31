import context
import lifecycle
import pank/context as c
import pank/lifecycle as hook
import pank/status
import pank/stop as s
import stop

pub fn refresh_requires_a_known_count_above_the_configured_minimum_test() {
  assert context.decide(c.Refresh(status.Present(101), 100)) == c.Skip
  let denied =
    c.Text("context_refresh is available only above 100 input tokens.")
  assert context.decide(c.Refresh(status.Present(100), 100)) == denied
  assert context.decide(c.Refresh(status.Present(99), 100)) == denied
  assert context.decide(c.Refresh(status.Absent, 100)) == denied
}

pub fn compaction_counts_added_bytes_at_budget_boundary_test() {
  let window = 75_000
  assert context.decide(c.Limit(74_999, 2, window)) == c.Skip
  assert context.decide(c.Limit(74_999, 3, window)) == c.Compact
  assert context.decide(c.Projected(224_999, window)) == c.Skip
  assert context.decide(c.Projected(225_000, window)) == c.Compact
}

pub fn context_does_not_prompt_for_a_handoff_test() {
  assert context.decide(c.Instructions) == c.Skip
}

pub fn continuation_cannot_trigger_another_handoff_test() {
  assert context.decide(c.Answer(False, "/handoff")) == c.Handoff
  assert context.decide(c.Answer(True, "/handoff")) == c.Skip
  assert context.decide(c.Answer(False, "/handoff later")) == c.Skip
}

pub fn identify_pank_only_for_tool_and_stop_hooks_test() {
  let assert hook.Run(_, "on_input", [], _, _) = lifecycle.command(hook.Input)
  let assert hook.Run(_, "on_tool", ["pank"], _, "bash") =
    lifecycle.command(hook.Tool("bash"))
  let assert hook.Run(_, "on_stop", ["pank"], _, _) =
    lifecycle.command(hook.Stop)
}

pub fn invalid_tool_decision_denies_instead_of_warning_test() {
  let tool = hook.Tool("write")
  let malformed = hook.Malformed("bad response")
  let invalid = hook.Deny("Invalid on_tool decision")
  assert lifecycle.result(tool, malformed) == invalid
  assert lifecycle.result(tool, hook.Plain("allow")) == invalid
  assert lifecycle.result(hook.Input, malformed) == hook.Warn("bad response")
}

pub fn tool_denial_preserves_reason_test() {
  let tool = hook.Tool("write")
  let denied = hook.ToolDecision(True, "read only")
  assert lifecycle.result(tool, denied) == hook.Deny("read only")
  assert lifecycle.result(tool, hook.ToolDecision(False, "")) == hook.Allow
}

pub fn notify_only_after_success_with_no_active_workers_test() {
  assert stop.notify(s.Stop(s.User, 1, s.Done)) == s.Skip
  assert stop.notify(s.Stop(s.WorkerNotice, 0, s.Done)) == s.Notify
  assert stop.notify(s.Stop(s.WorkerNotice, 0, s.Cancelled)) == s.Skip
  assert stop.notify(s.Stop(s.WorkerNotice, 0, s.Failed)) == s.Skip
}
