import pank/chat as c
import pank/status as s

const cache_warning_seconds = 300

fn rows(target: String, lines: List(String)) -> List(c.MessageRow) {
  c.map(lines, fn(line) { c.MessageRow(target: target, text: line) })
}

fn cache_countdown(seconds: Int) -> String {
  let rest = seconds % 60
  let pad = case rest < 10 {
    True -> "0"
    False -> ""
  }
  s.number(seconds / 60) <> ":" <> pad <> s.number(rest)
}

fn cache_age(seconds: Int) -> String {
  case seconds {
    n if n < 60 -> s.number(n) <> "s ago"
    n if n < 3600 -> s.number(n / 60) <> "m ago"
    n if n < 86_400 -> s.number(n / 3600) <> "h ago"
    n -> s.number(n / 86_400) <> "d ago"
  }
}

fn cache_warning(window: s.Optional(c.CacheWindow)) -> List(c.MessageRow) {
  case window {
    s.Absent -> []
    s.Present(c.CacheWindow(lifetime, sent, now)) -> {
      let left = sent + lifetime - now
      case left {
        n if n > cache_warning_seconds -> []
        n if n > 0 -> [
          c.MessageRow(
            target: "messages.cache",
            text: "Prompt cache expires in " <> cache_countdown(n),
          ),
        ]
        n -> [
          c.MessageRow(
            target: "messages.cache",
            text: "Prompt cache expired "
              <> cache_age(0 - n)
              <> ". Use /reference-this to continue in a fresh session.",
          ),
        ]
      }
    }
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
