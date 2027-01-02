import pank/budget
import pank/facts
import pank/sources
import pank/status

fn meter(label: String, amount: Int, color: String) -> String {
  "[[status.label]]" <> label <> ": " <> color <> status.percent(amount)
}

fn context(data: status.Status) -> String {
  case data.usage, data.context {
    status.Present(status.Usage(status.Present(input), _)),
      status.Present(budget)
    -> {
      let amount = status.ratio(input, budget)
      let color = case amount {
        n if n >= 75_000_000 -> "[[status.error]]"
        n if n >= 50_000_000 -> "[[status.warning]]"
        _ -> "[[status.meter]]"
      }
      "  " <> meter("Context", amount, color)
    }
    _, _ -> ""
  }
}

fn quota(label: String, window: status.Optional(status.Window)) -> String {
  case window {
    status.Absent -> ""
    status.Present(value) -> {
      let left = status.remaining(value)
      let color = case left {
        n if n < 20_000_000 -> "[[status.error]]"
        n if n <= 40_000_000 -> "[[status.warning]]"
        _ -> "[[status.meter]]"
      }
      meter(label, left, color)
    }
  }
}

fn hook(value: status.Hook) -> String {
  case value {
    status.Idle -> "[[status.label]]󰛢"
    status.Pending(_) -> "[[status.warning]]󰛢●"
    status.Success(_) -> "[[status.meter]]󰛢✓"
    status.Failure(_) -> "[[status.error]]󰛢✗"
  }
}

fn cache(usage: status.Optional(status.Usage)) -> String {
  let value = case usage {
    status.Present(status.Usage(_, status.Miss(_))) -> "[[status.error]]MISS"
    status.Present(status.Usage(_, status.Measured(hit, total))) -> {
      let amount = status.ratio(hit, total)
      "[[status.value]]" <> status.percent(amount)
    }
    _ -> "[[status.value]]?"
  }
  "  [[status.label]]Cache: " <> value
}

fn messages(data: status.Status) -> String {
  case status.lookup(data.published, "messenger.unread") {
    status.Present(sources.Text(n)) if n != "0" -> "[[status.warning]]󰇰" <> n
    _ -> "[[status.label]]󰇰"
  }
}

fn count(icon: String, total: Int) -> String {
  case total {
    0 -> "[[status.label]]" <> icon
    n -> "[[status.value]]" <> icon <> status.number(n)
  }
}

fn ci(data: status.Status) -> String {
  case status.lookup(data.published, "woodpecker.watches") {
    status.Present(sources.Progress(problems, _)) if problems > 0 ->
      "[[status.error]]󱗆!"
    status.Present(sources.Progress(_, total)) if total > 0 ->
      "[[status.value]]󱗆" <> status.number(total)
    _ -> "[[status.label]]󱗆"
  }
}

fn spaced(row: String) {
  case row {
    "" -> ""
    _ -> "  " <> row
  }
}

pub fn render(data: status.Status) -> status.Rows {
  let model =
    "[[status.value]]"
    <> facts.provider_name(data.facts.provider)
    <> "/"
    <> facts.model_name(data.facts.model)
    <> ":"
    <> status.thinking(data)
    <> "[[status.value]]"
  let short = quota("5h", data.short)
  let long = quota("7d", data.long)
  let #(first, second) = budget.rows(data, short, long)
  let body =
    context(data) <> cache(data.usage) <> spaced(first) <> spaced(second)
  let width = facts.columns(data.facts.width) - 2
  let icons = [
    status.Fixed(4, hook(data.hook), ""),
    status.Fixed(4, messages(data), "+"),
    status.Fixed(4, count("󰆍", data.processes + data.worker_jobs), "+"),
    status.Fixed(4, count("󰚩", data.agents), "+"),
    status.Remaining(ci(data), "+"),
  ]
  case width {
    n if n <= 19 -> [icons]
    n if n < 72 -> [[status.Fixed(n - 19, body, "…"), ..icons]]
    n -> [[status.Fixed(n - 19, model <> body, "…"), ..icons]]
  }
}
