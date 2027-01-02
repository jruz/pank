import pank/facts
import pank/sources

pub type Optional(a) {
  Absent
  Present(a)
}

pub type Hook {
  Idle
  Pending(String)
  Success(String)
  Failure(String)
}

pub type Window {
  Window(used_millionths: Int, minutes: Optional(Int))
}

pub type Cache {
  Unknown
  Measured(cached: Int, input: Int)
  Miss(input: Int)
}

pub type Usage {
  Usage(input: Optional(Int), cache: Cache)
}

pub type Fact {
  Fact(name: String, value: sources.Fact)
}

pub fn lookup(items: List(Fact), key: String) -> Optional(sources.Fact) {
  case items {
    [] -> Absent
    [Fact(name, value), ..] if name == key -> Present(value)
    [_, ..rest] -> lookup(rest, key)
  }
}

pub type Billable {
  Billable(
    model: String,
    utc_hour_of_week: Int,
    uncached: Int,
    cached: Int,
    output: Int,
  )
}

pub type Status {
  Status(
    facts: facts.Facts,
    label: String,
    effort: String,
    letters: List(String),
    modes: List(String),
    context: Optional(Int),
    usage: Optional(Usage),
    short: Optional(Window),
    long: Optional(Window),
    state: String,
    phase: String,
    path: String,
    folders: List(String),
    has_input: Bool,
    processes: Int,
    worker_jobs: Int,
    agents: Int,
    hook: Hook,
    account: Optional(String),
    files: List(Fact),
    published: List(Fact),
    model_parts: List(String),
    billable: List(Billable),
    balance: Optional(String),
    utc_hour_of_week: Optional(Int),
  )
}

pub type Cell {
  Fixed(Int, String, String)
  Remaining(String, String)
}

pub type Rows =
  List(List(Cell))

pub fn number(n: Int) -> String {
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
    _ -> number(n / 10) <> number(n % 10)
  }
}

pub fn size(items: List(a)) -> Int {
  case items {
    [] -> 0
    [_, ..rest] -> 1 + size(rest)
  }
}

pub fn contains(items: List(a), value: a) -> Bool {
  case items {
    [] -> False
    [item, ..rest] -> item == value || contains(rest, value)
  }
}

pub fn repeat(text: String, n: Int) -> String {
  case n <= 0 {
    True -> ""
    False -> text <> repeat(text, n - 1)
  }
}

pub fn ratio(used: Int, total: Int) -> Int {
  case used, total {
    _, 0 -> 0
    n, _ if n <= 0 -> 0
    n, t if n >= t -> 100_000_000
    _, _ -> { used * 100_000_000 + total / 2 } / total
  }
}

pub fn remaining(window: Window) -> Int {
  case window.used_millionths {
    n if n <= 0 -> 100_000_000
    n if n >= 100_000_000 -> 0
    n -> 100_000_000 - n
  }
}

pub fn bar(amount: Int, filled: String, empty: String) -> String {
  let count = { amount + 9_999_999 } / 10_000_000
  filled <> repeat("━", count) <> empty <> repeat("─", 10 - count)
}

pub fn percent(amount: Int) -> String {
  number({ amount + 500_000 } / 1_000_000) <> "%"
}

fn color(colors: List(String), index: Int) -> String {
  case colors, index {
    [value, ..], 0 -> value
    [_, ..rest], _ -> color(rest, index - 1)
    [], _ -> panic as "Incomplete color scale"
  }
}

fn gradient(
  letters: List(String),
  colors: List(String),
  index: Int,
  end: Int,
) -> String {
  case letters {
    [] -> ""
    [first, ..rest] -> {
      let slot = { index * { size(colors) - 1 } + end / 2 } / end
      "[["
      <> color(colors, slot)
      <> "]]"
      <> first
      <> gradient(rest, colors, index + 1, end)
    }
  }
}

pub fn fast(letters: List(String)) -> String {
  let colors = case size(letters) {
    5 -> ["#facc15", "#fdad00", "#fe8c00", "#fc661b", "#ef4444"]
    6 -> ["#facc15", "#fdb300", "#fe9a00", "#fe7d00", "#fa5f26", "#ef4444"]
    _ -> [
      "#facc15",
      "#fcc500",
      "#fcbe00",
      "#fdb700",
      "#fdb000",
      "#fda900",
      "#fea200",
      "#fe9b00",
      "#fe9400",
      "#fe8c00",
      "#fe8400",
      "#fe7b00",
      "#ff7200",
      "#fe6a13",
      "#fb6221",
      "#f95b2c",
      "#f65335",
      "#f34c3d",
      "#ef4444",
    ]
  }
  gradient(letters, colors, 0, size(letters) - 1)
}

fn duration(value: Int, unit: String, rest: Int, smaller: String) -> String {
  let main = number(value) <> unit
  case rest {
    0 -> main
    _ -> main <> " " <> number(rest) <> smaller
  }
}

pub type Timing {
  Timing(
    provider: String,
    cached: Bool,
    last_activity: Int,
    lifetime: Int,
    now: Int,
    input_tokens: Optional(Int),
    reference_min_tokens: Int,
  )
}

pub type SessionContext {
  Unavailable
  Active(timing: Timing, window: Int)
  Budget(input: Int, added: Int, window: Int)
  ModelChanged(
    previous: String,
    selected: String,
    input_tokens: Optional(Int),
    reference_min_tokens: Int,
    window: Int,
  )
}

pub type NextContext {
  Continue
  Reference(target: String, text: String)
  Compact(target: String, text: String)
}

pub fn elapsed_age(minutes: Int) -> String {
  case minutes {
    0 -> "just now"
    n if n < 60 -> number(n) <> "m ago"
    n if n < 1440 -> duration(n / 60, "h", n % 60, "m") <> " ago"
    n -> duration(n / 1440, "d", n / 60 % 24, "h") <> " ago"
  }
}

pub fn thinking(data: Status) -> String {
  case contains(data.modes, "fast"), data.effort {
    True, _ -> fast(data.letters)
    _, "persistent" -> "[[#a855f7]]persistent"
    _, effort -> effort
  }
}
