import pank/listener as l
import pank/sources

pub fn register() -> l.Registration {
  l.Registered("tick", [l.Sessions])
}

fn pulse(next: String) -> l.Update {
  let value = sources.Text(next)
  let display = l.Publish("beat", value)
  let timer = l.Timer("next", 1000, l.Session)
  let state = case next {
    "tick" -> "tock"
    _ -> "tick"
  }
  l.Updated(state, [display, timer])
}

pub fn update(state: String, event: l.Event) -> l.Update {
  case event {
    l.Opened(_) | l.Attached(_) | l.Elapsed("next") -> pulse(state)
    _ -> l.Updated(state, [])
  }
}
