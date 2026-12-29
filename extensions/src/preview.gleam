import pank/preview as p

pub fn render(state: String) -> p.Preview {
  let detail = case state {
    "pending" -> "Pending · waiting for a runner"
    "running" -> "Running · step 2/4: tests"
    "failure" -> "Failed · tests exited 1\n  example.rs:42: expected 3, found 4"
    "monitoring-error" -> "Monitoring unavailable · last known state: running"
    _ -> ""
  }
  case detail {
    "" -> p.Unknown
    text ->
      p.Card("Sample pipeline · owner/repo #42 · main @ a1b2c3d\n  " <> text)
  }
}
