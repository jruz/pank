import pank/status as s

pub fn decide(input: s.SessionContext) -> s.NextContext {
  case input {
    s.Unavailable -> s.Continue
    s.Reopened -> reference("Session reopened")
    s.Active(s.Timing("claude", False, ..)) -> s.Continue
    s.Active(s.Timing(
      input_tokens: s.Present(tokens),
      reference_min_tokens: minimum,
      ..,
    ))
      if tokens < minimum
    -> s.Continue
    s.Active(data) if data.now < data.sent + data.lifetime -> s.Continue
    s.Active(data) -> expired(data.received, data.now)
  }
}

fn expired(received: s.Optional(Int), now: Int) -> s.NextContext {
  case received {
    s.Present(at) if at <= now -> {
      let age = s.elapsed_age({ now - at } / 60)
      reference("Last message " <> age)
    }
    _ -> s.Continue
  }
}

fn reference(reason: String) -> s.NextContext {
  s.Reference(
    "messages.reference",
    reason <> ". The next message will use fresh context with a reference.",
  )
}
