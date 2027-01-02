import pank/input as i
import pank/scenario

pub fn input() {
  let menu =
    i.Suggestions([
      i.Choice("src/main.rs", "  file", True),
      i.Choice("src/lib.rs", "  file", False),
    ])
  let keys = i.Listing([i.Key("OPENAI_API_KEY", True, False, True)], "", False)
  [
    scenario.Scenario("completion", #(
      ["Review @src/"],
      i.Facts([], [], "idle", "", "0", "chat", menu, i.Closed),
    )),
    scenario.Scenario("keys", #(
      [],
      i.Facts([], [], "idle", "", "0", "chat", i.Hidden, keys),
    )),
  ]
}
