import pank/interface as i
import pank/scenario

pub fn interface() {
  [scenario.Scenario("cancel", i.Prompt("chat", "true", False))]
}

pub fn notices() {
  [
    scenario.Scenario("handoff", i.Handoff("Review changes")),
    scenario.Scenario("budget", i.Budget(i.Count(42_000))),
  ]
}
