import pank/facts
import pank/scenario
import pank/status as s

pub fn active() {
  s.Status(
    facts.sample(),
    "Pank",
    "high",
    ["P", "a", "n", "k"],
    ["fast"],
    s.Present(128_000),
    s.Present(s.Usage(s.Present(42_000), s.Measured(40_000, 42_000))),
    s.Present(s.Window(78_000_000, s.Present(90))),
    s.Absent,
    "working",
    "streaming",
    "/workspace/project",
    ["workspace", "project"],
    True,
    2,
    1,
    1,
    s.Idle,
    s.Present("work"),
    [],
    [],
    ["model"],
    [],
    s.Absent,
    s.Absent,
  )
}

pub fn statusline() {
  [scenario.Scenario("active", active())]
}

pub fn cache() {
  [
    scenario.Scenario("budget", s.Budget(75_000, 0, 75_000)),
    scenario.Scenario(
      "expired",
      s.Active(
        s.Timing(
          "claude",
          True,
          100,
          300,
          700,
          s.Present(160),
          s.Present(42_000),
          10_000,
        ),
        75_000,
      ),
    ),
  ]
}
