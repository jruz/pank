import pank/listener as l
import pank/sources

pub fn register() -> l.Registration(String) {
  l.Registered("tick", [l.Sessions])
}

fn pulse(next: String) -> l.Update(String) {
  let value = sources.Text(next)
  let display = l.Publish("beat", value)
  let timer = l.Timer("next", 1000, l.Session)
  let state = case next {
    "tick" -> "tock"
    _ -> "tick"
  }
  l.Updated(state, [display, timer])
}

pub fn update(state: String, event: l.Event, _: l.Text) -> l.Update(String) {
  case event {
    l.Opened(_) | l.Attached(_) | l.Elapsed("next") -> pulse(state)
    _ -> l.Updated(state, [])
  }
}

pub fn scenarios() {
  [l.scenario("tick", l.Opened(l.Startup), [])]
}
