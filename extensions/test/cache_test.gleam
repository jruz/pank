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
  assert cache.render(s.Present(active)) == s.Hidden
  assert cache.render(s.Present(data))
    == s.Expired(
      "messages.reference",
      "Last message 59m ago. The next message will use fresh context with a reference.",
    )
  let small = s.Timing(..data, input_tokens: s.Present(19_999))
  assert cache.render(s.Present(small)) == s.Hidden
  let raised = s.Timing(..data, reference_min_tokens: 20_001)
  assert cache.render(s.Present(raised)) == s.Hidden
}
