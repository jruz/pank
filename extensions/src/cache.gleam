import pank/status as s

pub fn render(input: s.Optional(s.Timing)) -> s.CacheNotice {
  case input {
    s.Absent -> s.Hidden
    s.Present(s.Timing("claude", False, ..)) -> s.Hidden
    s.Present(s.Timing(
      input_tokens: s.Present(tokens),
      reference_min_tokens: minimum,
      ..,
    ))
      if tokens < minimum
    -> s.Hidden
    s.Present(data) if data.now < data.sent + data.lifetime -> s.Hidden
    s.Present(data) -> expired(data.received, data.now)
  }
}

fn expired(received: s.Optional(Int), now: Int) -> s.CacheNotice {
  case received {
    s.Present(at) if at <= now -> {
      let age = s.elapsed_age({ now - at } / 60)
      s.Expired(
        "messages.reference",
        "Last message "
          <> age
          <> ". The next message will use fresh context with a reference.",
      )
    }
    _ -> s.Hidden
  }
}
