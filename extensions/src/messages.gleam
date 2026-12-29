import pank/chat as c
import pank/status as s

const cache_warning_seconds = 300

fn rows(target: String, lines: List(String)) -> List(c.MessageRow) {
  c.map(lines, fn(line) { c.MessageRow(target: target, text: line) })
}

fn duration(value: Int, unit: String, rest: Int, smaller: String) -> String {
  let main = s.number(value) <> unit
  case rest {
    0 -> main
    _ -> main <> " " <> s.number(rest) <> smaller
  }
}

fn cache_age(minutes: Int) -> String {
  case minutes {
    0 -> "just now"
    n if n < 60 -> s.number(n) <> "m ago"
    n if n < 1440 -> duration(n / 60, "h", n % 60, "m") <> " ago"
    n -> duration(n / 1440, "d", n / 60 % 24, "h") <> " ago"
  }
}

fn countdown(left: Int) -> List(c.MessageRow) {
  case left {
    n if n > cache_warning_seconds -> []
    n if n > 0 -> [
      c.MessageRow(
        target: "messages.cache",
        text: "Prompt cache may expire in "
          <> s.number({ n + 59 } / 60)
          <> " min",
      ),
    ]
    n -> [
      c.MessageRow(
        target: "messages.error",
        text: "Prompt cache expired! (" <> cache_age({ 0 - n } / 60) <> ")",
      ),
      c.MessageRow(
        target: "messages.reference",
        text: "run /reference-this to continue",
      ),
    ]
  }
}

fn cache_warning(window: s.Optional(c.CacheWindow)) -> List(c.MessageRow) {
  case window {
    s.Absent -> []
    s.Present(c.CacheWindow("claude", False, ..)) -> []
    s.Present(data) -> countdown(data.sent + data.lifetime - data.now)
  }
}

pub fn render(data: c.MessagesSnapshot) -> List(c.MessageRow) {
  let hints = rows("messages.hint", data.hints)
  let errors = rows("messages.error", data.errors)
  let cache = cache_warning(data.cache)
  let feedback = rows("messages.hint", data.feedback)
  let tail = c.append(cache, feedback)
  let with_errors = c.append(errors, tail)
  c.append(hints, with_errors)
}
