import context
import gleeunit
import pank/context as c
import pank/status

pub fn main() {
  gleeunit.main()
}

pub fn context_budget_reserves_window_space_test() {
  let window = status.Present(100_000)
  assert context.budget(window) == 75_000
}

pub fn context_budget_caps_large_windows_test() {
  let window = status.Present(1_000_000)
  assert context.budget(window) == 400_000
}

pub fn cache_separates_requests_test() {
  let first = c.Request(1, status.Absent, status.Absent, True)
  let second = c.Request(2, status.Absent, status.Absent, False)
  assert context.decide(c.Cache([second, first]))
    == c.Text(
      "Request 1: usage not reported [saved]\nRequest 2: usage not reported",
    )
}
