import context
import gleeunit
import pank/config
import pank/context as c
import pank/status

pub fn main() {
  gleeunit.main()
}

pub fn context_limit_precedence_test() {
  let overrides = [
    config.ProviderLimit("a", 50),
    config.ModelLimit("a", "x", 75),
  ]
  let global = config.Present(25)
  let window = config.Present(100)
  assert config.effective_limit("a", "x", window, global, overrides)
    == config.Present(75)
  assert config.effective_limit("a", "y", window, global, overrides)
    == config.Present(50)
  assert config.effective_limit("b", "x", window, global, overrides) == global
}

pub fn context_limit_boundaries_test() {
  let large = config.Present(1_000_000)
  let small = config.Present(1)
  assert config.effective_limit("a", "x", large, config.Absent, []) == large
  assert config.effective_limit("a", "x", small, large, []) == small
  assert config.effective_limit("a", "x", config.Absent, large, []) == large
  assert config.effective_limit("a", "x", config.Absent, config.Absent, [])
    == config.Absent
}

pub fn cache_separates_requests_test() {
  let first = c.Request(1, status.Absent, status.Absent, True)
  let second = c.Request(2, status.Absent, status.Absent, False)
  assert context.decide(c.Cache([second, first]))
    == c.Text(
      "Request 1: usage not reported [saved]\nRequest 2: usage not reported",
    )
}
