import context
import interface
import pank/config
import pank/interface as i
import pank/status as s

pub fn reference_notice_test() {
  let notice = interface.feedback(i.Continued(i.Count(144_000)))
  assert notice == "Context referenced · 144k tokens"
}

pub fn reference_minimum_test() {
  let minimum = config.defaults().reference_min_tokens
  assert minimum == 20_000
  let data =
    s.Timing(
      "codex",
      True,
      0,
      300,
      3600,
      s.Present(60),
      s.Present(20_000),
      minimum,
    )
  let active = s.Timing(..data, lifetime: 3900)
  assert context.next(s.Fork(s.Present(active), 60_000, 75_000)) == s.Continue
  assert context.next(s.Fork(s.Present(data), 30, 75_000)) == s.Continue
  assert context.next(s.Fork(s.Present(data), 60_000, 75_000))
    == context.next(s.Active(data, 75_000))
  assert context.next(s.Active(active, 75_000)) == s.Continue
  assert context.next(s.Active(data, 75_000))
    == s.Reference(
      "messages.reference",
      "Last message 59m ago. The next message will use fresh context with a reference.",
    )
  let compact =
    s.Compact(
      "messages.reference",
      "Context limit reached. The next message will compact context.",
    )
  assert context.next(s.Active(active, 20_000)) == compact
  assert context.next(s.Budget(19_999, 3, 20_000)) == compact
  assert context.next(s.Budget(19_999, 2, 20_000)) == s.Continue
  assert context.next(s.Active(data, 20_000))
    == context.next(s.Active(data, 75_000))
  let small = s.Timing(..data, input_tokens: s.Present(19_999))
  assert context.next(s.Active(small, 75_000)) == s.Continue
  let raised = s.Timing(..data, reference_min_tokens: 20_001)
  assert context.next(s.Active(raised, 75_000)) == s.Continue
}

pub fn session_context_test() {
  assert context.next(s.Unavailable) == s.Continue
  let fresh =
    s.Timing(
      "codex",
      True,
      0,
      3600,
      120,
      s.Present(4),
      s.Present(202_831),
      20_000,
    )
  assert context.next(s.Active(fresh, 272_000)) == s.Continue
  assert context.next(s.Active(s.Timing(..fresh, now: 3600), 272_000))
    == s.Reference(
      "messages.reference",
      "Last message 59m ago. The next message will use fresh context with a reference.",
    )
}
