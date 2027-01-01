import pank/context as c
import pank/scenario
import pank/status as s

pub fn context() {
  [
    scenario.Scenario(
      "turns",
      #(
        c.Context(
          1,
          8000,
          s.Present(6000),
          False,
          2,
          "",
          s.Present(12_000),
          128_000,
        ),
        [
          c.Turn(1, 2000, True, False, True, 70, "Review changes"),
          c.Turn(2, 450, False, True, False, 70, "Run checks"),
        ],
      ),
    ),
    scenario.Scenario(
      "sessions",
      #(c.Sessions("open", "", 1, 1, c.Ready), [
        c.Saved("demo", 1200, 60, False, True, 70, "Review changes"),
      ]),
    ),
  ]
}

pub fn notices() {
  [
    scenario.Scenario("empty", c.Workflow("unknown", False, True)),
    scenario.Scenario(
      "usage",
      c.Usage("Usage", s.Present(42_000), 128_000, 50_000, []),
    ),
  ]
}
