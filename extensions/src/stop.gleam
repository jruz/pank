import pank/stop

fn digits(n: Int) -> String {
  case n {
    0 -> "0"
    1 -> "1"
    2 -> "2"
    3 -> "3"
    4 -> "4"
    5 -> "5"
    6 -> "6"
    7 -> "7"
    8 -> "8"
    9 -> "9"
    _ -> digits(n / 10) <> digits(n % 10)
  }
}

pub fn reminder(tokens: stop.Tokens) -> stop.Reminder {
  case tokens {
    stop.Count(count) if count > 200_000 ->
      stop.Remind(
        "Previous turn stopped at "
        <> digits(count)
        <> " input tokens. Aim for 200k and stay below 300k. Preserve the full transcript.",
      )
    _ -> stop.NoReminder
  }
}

pub fn notify(event: stop.Stop) -> stop.Decision {
  case event.outcome, event.active_subagents {
    stop.Done, 0 -> stop.Notify
    _, _ -> stop.Skip
  }
}
