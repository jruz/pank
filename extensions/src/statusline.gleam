import pank/budget
import pank/facts
import pank/sources
import pank/status

fn meter(label: String, amount: Int, color: String) -> String {
  "[[status.label]]"
  <> label
  <> ": "
  <> status.bar(amount, color, "[[status.label]]")
  <> "[[status.value]] "
  <> status.percent(amount)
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

fn hooks(hook: status.Hook) -> String {
  let prefix = "  [[status.label]]Hooks: [[status.value]]"
  case hook {
    status.Idle -> ""
    status.Pending(name) ->
      prefix <> name <> " [[status.warning]]●[[status.value]]"
    status.Success(name) ->
      prefix <> name <> " [[status.meter]]✓[[status.value]]"
    status.Failure(name) ->
      prefix <> name <> " [[status.error]]✗[[status.value]]"
  }
}

fn activity(data: status.Status) -> String {
  let cache = case data.usage {
    status.Present(status.Usage(_, status.Miss(_))) ->
      "  [[status.label]]Cache:[[status.value]] [[status.error]]MISS[[status.value]]"
    status.Present(status.Usage(_, status.Measured(hit, total))) -> {
      let amount = status.ratio(hit, total)
      "  [[status.label]]Cache:[[status.value]] " <> status.percent(amount)
    }
    _ -> "  [[status.label]]Cache:[[status.value]] ?"
  }
  let agents = case data.agents {
    0 -> ""
    n -> "  [[status.label]]Agents:[[status.value]] " <> status.number(n)
  }
  let account = case data.account {
    status.Absent -> ""
    status.Present(name) ->
      "  [[status.label]]Account:[[status.value]] " <> name
  }
  let messages = case status.lookup(data.published, "messenger.unread") {
    status.Present(sources.Text(n)) if n != "0" ->
      "  [[status.warning]]Messages: " <> n <> " unread[[status.value]]"
    _ -> ""
  }
  let pipelines = case status.lookup(data.published, "woodpecker.watches") {
    status.Present(sources.Progress(problems, _)) if problems > 0 ->
      "  [[status.error]]CI: retrying[[status.value]]"
    status.Present(sources.Progress(_, total)) if total > 0 ->
      "  [[status.label]]CI:[[status.value]] "
      <> status.number(total)
      <> " watched"
    _ -> ""
  }
  cache <> agents <> account <> messages <> pipelines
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
    model
    <> hooks(data.hook)
    <> context(data)
    <> spaced(first)
    <> spaced(second)
    <> activity(data)
  [[status.Remaining(body, "")]]
}
