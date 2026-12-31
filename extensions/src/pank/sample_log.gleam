import pank/scenario
import pank/tools

pub fn log() {
  [
    scenario.Scenario("follow", #(
      ["Building project", "Tests passed"],
      tools.LogHeading("job://1/1", "", False, "", ""),
    )),
  ]
}
