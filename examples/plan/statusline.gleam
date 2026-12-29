import pank/facts
import pank/sources
import pank/status as s

const plain = "[[reset]]"

const muted = "[[#808080]]"

const dim = "[[#666666]]"

const accent = "[[#8abeb7]]"

const warning = "[[#ff9900]]"

const error = "[[#cc6666]]"

const purple = "[[#a855f7]]"

fn field(label: String, value: String) -> String {
  muted <> label <> " " <> plain <> value
}

fn meter(label: String, amount: Int, color: String, details: String) -> String {
  field(label, s.bar(amount, color, dim) <> plain <> " " <> details)
}

fn percent(amount: Int) -> String {
  let pad = case amount < 9_500_000 {
    True -> " "
    False -> ""
  }
  pad <> s.percent(amount)
}

fn portion(amount: Int, detail: String) -> String {
  percent(amount) <> " (" <> detail <> ")"
}

fn tokens(n: Int) -> String {
  case n {
    n if n < 1000 -> s.number(n)
    n if n < 999_500 -> s.number({ n + 500 } / 1000) <> "k"
    _ -> {
      let tenths = { n + 50_000 } / 100_000
      s.number(tenths / 10) <> "." <> s.number(tenths % 10) <> "m"
    }
  }
}

fn token_portion(amount: Int, n: Int) -> String {
  case n {
    0 -> percent(amount)
    _ -> {
      let detail = tokens(n)
      portion(amount, detail)
    }
  }
}

fn context(data: s.Status) -> String {
  let used = case data.usage, data.has_input {
    s.Present(s.Usage(s.Present(n), _)), _ -> s.Present(n)
    _, False -> s.Present(0)
    _, True -> s.Absent
  }
  case used, data.context {
    s.Absent, _ -> meter("Context:", 0, dim, "...")
    s.Present(0), s.Absent -> meter("Context:", 0, dim, " --")
    s.Present(n), s.Absent ->
      meter("Context:", 0, dim, " -- (" <> tokens(n) <> ")")
    s.Present(n), s.Present(limit) -> {
      let amount = s.ratio(n, limit)
      let color = case amount {
        n if n >= 75_000_000 -> error
        n if n >= 50_000_000 -> warning
        _ -> accent
      }
      let detail = token_portion(amount, n)
      meter("Context:", amount, color, detail)
    }
  }
}

fn cache(data: s.Status) -> String {
  case data.usage {
    s.Present(s.Usage(_, s.Miss(_))) ->
      meter("Cache:  ", 0, error, error <> "MISS" <> plain)
    s.Present(s.Usage(_, s.Measured(hits, input))) -> {
      let amount = s.ratio(hits, input)
      let detail = token_portion(amount, hits)
      meter("Cache:  ", amount, accent, detail)
    }
    _ -> meter("Cache:  ", 0, accent, "?")
  }
}

fn plan(data: s.Status) -> String {
  case s.lookup(data.files, "plan") {
    s.Absent -> meter("PLAN.md:", 0, accent, "...")
    s.Present(sources.Progress(done, total)) -> {
      let amount = case total {
        0 -> 100_000_000
        _ -> s.ratio(done, total)
      }
      let fraction = s.number(done) <> "/" <> s.number(total)
      let detail = portion(amount, fraction)
      meter("PLAN.md:", amount, accent, detail)
    }
    s.Present(sources.Unavailable) ->
      meter("PLAN.md:", 0, accent, "not-available")
    _ -> meter("PLAN.md:", 0, accent, error <> "err")
  }
}

fn units(n: Int, unit: String, rest: Int, suffix: String) -> String {
  let tail = case rest {
    0 -> ""
    _ -> " " <> s.number(rest) <> suffix
  }
  s.number(n) <> unit <> tail
}

fn duration(minutes: s.Optional(Int)) -> String {
  case minutes {
    s.Absent -> "--"
    s.Present(n) if n < 60 -> s.number(n) <> "m"
    s.Present(n) if n < 1440 -> units(n / 60, "h", n % 60, "m")
    s.Present(n) -> units(n / 1440, "d", n % 1440 / 60, "h")
  }
}

fn quota(
  data: s.Status,
  label: String,
  window: s.Optional(s.Window),
) -> String {
  case facts.provider_name(data.facts.provider), window {
    "deepseek", _ -> ""
    _, s.Absent -> {
      let detail = case data.state {
        "failed" -> error <> "err"
        "pending" -> "..."
        _ -> ""
      }
      meter(label, 0, dim, detail)
    }
    _, s.Present(w) -> {
      let left = s.remaining(w)
      let color = case left {
        n if n < 20_000_000 -> error
        n if n <= 40_000_000 -> warning
        _ -> accent
      }
      let style = case data.state {
        "failed" -> warning
        _ -> plain
      }
      let time = duration(w.minutes)
      let detail = style <> portion(left, time)
      meter(label, left, color, detail)
    }
  }
}

fn highlight(parts: List(String)) -> String {
  case parts {
    [] -> ""
    [name] -> {
      let color = case name {
        "luna" | "terra" | "flash" -> accent
        "sol" | "pro" | "opus" -> warning
        "astra" -> error
        _ -> purple
      }
      color <> name
    }
    [name, ..rest] -> name <> "-" <> highlight(rest)
  }
}

fn model(data: s.Status) -> String {
  let name = facts.model_name(data.facts.model)
  let display = case data.model_parts, name {
    ["deepseek", ..rest], "deepseek-" <> _ -> highlight(rest)
    ["gpt", version, first, ..more], _ -> {
      let rest = [first, ..more]
      "gpt-" <> version <> "-" <> highlight(rest)
    }
    _, "claude-opus" <> tail -> warning <> "opus" <> plain <> tail
    _, "claude-" <> tail -> tail
    _, _ -> name
  }
  field("Model:", display)
}

fn account(data: s.Status) -> String {
  let provider = facts.provider_name(data.facts.provider)
  let color = case provider {
    "codex" -> accent
    "claude" -> "[[#c86c51]]"
    "deepseek" -> "[[#94aeff]]"
    _ -> plain
  }
  case data.label, data.account {
    "", s.Absent -> field("Provider:", color <> provider)
    label, s.Absent -> field("Provider:", color <> label)
    "", s.Present(name) -> field("Account:", color <> name)
    label, s.Present(name) ->
      field("Account:", color <> label <> plain <> "/" <> name)
  }
}

fn hooks(hook: s.Hook) -> String {
  let detail = case hook {
    s.Idle -> ""
    s.Pending(name) -> name <> " " <> warning <> "●"
    s.Success(name) -> name <> " " <> accent <> "✓"
    s.Failure(name) -> name <> " " <> error <> "✗"
  }
  field("Hooks:", detail)
}

fn path(data: s.Status) -> String {
  let value = case data.folders {
    [last, parent, ..] -> ".../" <> parent <> "/" <> last
    _ -> data.path
  }
  field("Path:", value)
}

fn count(n: Int) -> String {
  case n {
    0 -> ""
    _ -> warning <> s.number(n)
  }
}

fn alerts(data: s.Status) -> String {
  let messages = case s.lookup(data.published, "messenger.unread") {
    s.Present(sources.Text(n)) if n != "0" ->
      "  " <> field("Messages:", warning <> n)
    _ -> ""
  }
  let ci = case s.lookup(data.published, "woodpecker.watches") {
    s.Present(sources.Progress(problems, _)) if problems > 0 ->
      "  " <> field("CI:", error <> "retrying")
    _ -> ""
  }
  messages <> ci
}

fn wide(left: String, middle: String, right: String) -> List(s.Cell) {
  [
    s.Fixed(35, left, "..."),
    s.Fixed(22, middle, "..."),
    s.Remaining(right, "..."),
  ]
}

fn narrow(parts: List(String)) -> s.Rows {
  case parts {
    [] -> []
    ["", ..rest] -> narrow(rest)
    [part, ..rest] -> [[s.Remaining(part, "...")], ..narrow(rest)]
  }
}

pub fn render(data: s.Status) -> s.Rows {
  let effort = s.thinking(data)
  let thinking = field("Thinking:", effort)
  let local = data.processes + data.worker_jobs
  let jobs = case s.lookup(data.published, "woodpecker.watches") {
    s.Present(sources.Progress(_, total)) -> count(local + total)
    _ -> count(local)
  }
  let process = field("Process:", jobs)
  let active = count(data.agents)
  let notices = alerts(data)
  let agents = field("Agents:", active) <> notices
  let used = context(data)
  let hits = cache(data)
  let progress = plan(data)
  let owner = account(data)
  let name = model(data)
  let hook = hooks(data.hook)
  let folder = path(data)
  let short = quota(data, "5h:", data.short)
  let long = quota(data, "7d:", data.long)
  case facts.columns(data.facts.width) - 2 < 88 {
    True -> {
      let visible = case data.agents, notices {
        0, "" -> ""
        _, _ -> agents
      }
      narrow([
        used,
        hits,
        progress,
        owner,
        name,
        thinking,
        hook,
        process,
        short,
        long,
        folder,
        visible,
      ])
    }
    False -> [
      wide(used, name, short),
      wide(hits, thinking, long),
      wide(progress, hook, folder),
      wide(owner, process, agents),
    ]
  }
}
