import context
import gleeunit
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
