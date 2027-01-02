import cache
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
  assert cache.decide(s.Active(active)) == s.Continue
  assert cache.decide(s.Active(data))
    == s.Reference(
      "messages.reference",
      "Last message 59m ago. The next message will use fresh context with a reference.",
    )
  let small = s.Timing(..data, input_tokens: s.Present(19_999))
  assert cache.decide(s.Active(small)) == s.Continue
  let raised = s.Timing(..data, reference_min_tokens: 20_001)
  assert cache.decide(s.Active(raised)) == s.Continue
}

pub fn session_context_test() {
  assert cache.decide(s.Unavailable) == s.Continue
  assert cache.decide(s.Reopened)
    == s.Reference(
      "messages.reference",
      "Session reopened. The next message will use fresh context with a reference.",
    )
}
