import pank/panel as p
import pank/sample_status
import pank/scenario

pub fn panel() {
  [scenario.Scenario("active", p.Snapshot(sample_status.active(), 24, [], []))]
}
