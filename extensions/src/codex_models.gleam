import pank/account as a
import pank/document
import pank/provider as p

const release_url = "https://api.github.com/repos/openai/codex/releases/latest"

const catalog_url =
  "https://chatgpt.com/backend-api/codex/models?client_version="

const client = "codex_cli_rs"

fn stop(reason: String) {
  a.notice("Codex models not refreshed: " <> reason)
}

fn request(stage: a.Stage) {
  case stage {
    a.Release(_) ->
      a.Request(
        release_url,
        p.Anonymous,
        [
          p.Header("Accept", "application/vnd.github+json"),
          p.Header("User-Agent", client),
        ],
        stage,
      )
    a.Catalog(version, _) ->
      a.Request(
        catalog_url <> version,
        p.Chatgpt,
        [
          p.Header("User-Agent", client <> "/" <> version),
          p.Header("originator", client),
        ],
        stage,
      )
    _ -> a.Done
  }
}

fn retry(stage: a.Stage, status: Int, failure: String, after: Int) {
  let #(source, n, next) = case stage {
    a.Release(i) -> #("Codex release", i, a.Release(i + 1))
    a.Catalog(v, i) -> #("model list", i, a.Catalog(v, i + 1))
    _ -> panic as "Unexpected discovery stage"
  }
  let transient =
    status == 408
    || status == 429
    || status >= 500
    || failure == "connection"
    || failure == "dns"
    || failure == "timeout"
  case transient && n < 3 {
    True -> {
      let delay = case n {
        0 -> 250
        1 -> 500
        _ -> 1000
      }
      let wait = case after * 1000 {
        ms if ms > delay -> ms
        _ -> delay
      }
      a.Timer(wait, next)
    }
    False ->
      case failure, status {
        "authentication", _ -> stop("ChatGPT login required")
        _, 0 -> stop(source <> " request failed (" <> failure <> ")")
        _, _ -> stop(source <> " returned HTTP " <> document.decimal(status))
      }
  }
}

fn choices(xs: List(document.Json), key: String) {
  case xs {
    [] -> []
    [x, ..rest] -> [document.get(x, key), ..choices(rest, key)]
  }
}

fn optional(key: String, value: document.Json, tail: List(document.Json)) {
  case value {
    document.Null -> tail
    x -> [document.Arr([document.Str(key), x]), ..tail]
  }
}

fn window(x: document.Json) {
  case x {
    document.Num(n) if n > 0 -> document.Str(document.decimal(n))
    document.Str(s) if s != "" -> x
    _ -> document.Null
  }
}

fn property(
  x: document.Json,
  key: String,
  field: String,
  tail: List(document.Json),
) {
  let value = document.get(x, field)
  optional(key, value, tail)
}

fn properties(x: document.Json) {
  let services = document.array(x, "service_tiers")
  let supported = document.array(x, "supported_reasoning_levels")
  let tiers = document.Arr([document.Str("tiers"), ..choices(services, "id")])
  let fields = property(x, "service-tier", "default_service_tier", [tiers])
  let fields = case document.get(x, "support_verbosity") {
    document.Flag(True) ->
      property(x, "verbosity", "default_verbosity", [
        document.Arr([
          document.Str("verbosities"),
          document.Str("low"),
          document.Str("medium"),
          document.Str("high"),
        ]),
        ..fields
      ])
    _ -> fields
  }
  let fields = case document.get(x, "supports_reasoning_summary_parameter") {
    document.Flag(False) -> fields
    _ ->
      property(x, "reasoning-summary", "default_reasoning_summary", [
        document.Arr([
          document.Str("summaries"),
          document.Str("none"),
          document.Str("auto"),
          document.Str("concise"),
          document.Str("detailed"),
        ]),
        ..fields
      ])
  }
  let levels =
    document.Arr([document.Str("levels"), ..choices(supported, "effort")])
  let fields =
    property(x, "effort", "default_reasoning_level", [levels, ..fields])
  let high = document.get(x, "max_context_window")
  let context = document.get(x, "context_window")
  let maximum = window(high)
  let fields = optional("maximum", maximum, fields)
  [document.Arr([document.Str("context"), window(context)]), ..fields]
}

fn valid(xs: List(document.Json)) {
  case xs {
    [] -> True
    [document.Str(_), ..rest] -> valid(rest)
    [document.Arr(fields), ..rest] -> valid(fields) && valid(rest)
    _ -> False
  }
}

fn lookup(xs: List(document.Json), key: document.Json) {
  case xs {
    [] -> []
    [document.Arr([k, ..values]), ..rest] if key == k -> values
    [_, ..rest] -> lookup(rest, key)
  }
}

fn names(xs: List(document.Json)) {
  case xs {
    [] -> []
    [document.Str(x), ..rest] -> [x, ..names(rest)]
    _ -> panic as "Invalid model data"
  }
}

fn short(s: String, acc: String) {
  case s {
    "000" -> acc <> "k"
    "0" <> rest -> short(rest, acc <> "0")
    "1" <> rest -> short(rest, acc <> "1")
    "2" <> rest -> short(rest, acc <> "2")
    "3" <> rest -> short(rest, acc <> "3")
    "4" <> rest -> short(rest, acc <> "4")
    "5" <> rest -> short(rest, acc <> "5")
    "6" <> rest -> short(rest, acc <> "6")
    "7" <> rest -> short(rest, acc <> "7")
    "8" <> rest -> short(rest, acc <> "8")
    "9" <> rest -> short(rest, acc <> "9")
    _ -> acc <> s
  }
}

fn describe(row: List(document.Json), key: String) {
  case key, lookup(row, document.Str(key)) {
    _, [] -> "unspecified"
    "context", [document.Str(s)] | "maximum", [document.Str(s)] -> short(s, "")
    _, xs -> {
      let labels = names(xs)
      document.join(labels, ", ")
    }
  }
}

fn changes(
  keys: List(String),
  old: List(document.Json),
  new: List(document.Json),
) {
  case keys {
    [] -> ""
    [k, ..rest] -> {
      let before = describe(old, k)
      let after = describe(new, k)
      let diff = case before == after {
        True -> ""
        False -> "  " <> k <> " " <> before <> " -> " <> after
      }
      diff <> changes(rest, old, new)
    }
  }
}

fn diff(
  rows: List(document.Json),
  other: List(document.Json),
  prefix: String,
  n: Int,
  lines: String,
  changed: Int,
  updates: String,
) {
  case rows {
    [] -> #(n, lines, changed, updates)
    [document.Arr([name, ..data]), ..rest] ->
      case lookup(other, name) {
        [] ->
          diff(
            rest,
            other,
            prefix,
            n + 1,
            lines <> "\n  " <> prefix <> " " <> document.string(name),
            changed,
            updates,
          )
        old if old == data || prefix == "-" ->
          diff(rest, other, prefix, n, lines, changed, updates)
        old -> {
          let keys = [
            "context",
            "maximum",
            "effort",
            "reasoning-summary",
            "verbosity",
            "service-tier",
            "levels",
            "summaries",
            "verbosities",
            "tiers",
          ]
          let line = "\n  " <> document.string(name) <> changes(keys, old, data)
          diff(rest, other, prefix, n, lines, changed + 1, updates <> line)
        }
      }
    _ -> panic as "Invalid model row"
  }
}

fn count(n: Int, label: String) {
  case n {
    0 -> ""
    _ -> " · " <> document.decimal(n) <> " " <> label
  }
}

fn publish(
  rows: List(document.Json),
  previous: List(document.Json),
  total: Int,
  skipped: Int,
) {
  let #(added, plus, updated, lines) = diff(rows, previous, "+", 0, "", 0, "")
  let #(removed, minus, _, _) = diff(previous, rows, "-", 0, "", 0, "")
  let summary =
    count(total, "available")
    <> count(added, "added")
    <> count(removed, "removed")
    <> count(updated, "updated")
    <> count(skipped, "skipped with invalid metadata")
    <> plus
    <> minus
    <> lines
  case rows == previous {
    True -> a.notice("Codex models up to date" <> summary)
    False -> a.SaveModels(rows, a.Report("Codex models refreshed" <> summary))
  }
}

fn rows(
  xs: List(document.Json),
  previous: List(document.Json),
  acc: List(document.Json),
  n: Int,
  skipped: Int,
) {
  case xs {
    [] if n == 0 -> stop("no usable models in the model list")
    [] -> publish(acc, previous, n, skipped)
    [x, ..rest] ->
      case document.get(x, "supported_in_api") {
        document.Flag(True) -> {
          let fields = properties(x)
          let row = [document.get(x, "slug"), ..fields]
          case valid(row) && lookup(fields, document.Str("levels")) != [] {
            True ->
              rows(rest, previous, [document.Arr(row), ..acc], n + 1, skipped)
            False -> rows(rest, previous, acc, n, skipped + 1)
          }
        }
        _ -> rows(rest, previous, acc, n, skipped)
      }
  }
}

fn reverse(xs: List(document.Json), acc: List(document.Json)) {
  case xs {
    [] -> acc
    [x, ..rest] -> reverse(rest, [x, ..acc])
  }
}

pub fn update(event: a.Event) -> a.Effect {
  case event {
    a.Subscribe -> a.Listen("/codex-models")
    a.Command(_, _) -> a.Notice("Refreshing Codex models...", a.Release(0))
    a.Resume(stage) -> request(stage)
    a.Response(stage, status, failure, after, _, _, _) if failure != "" ->
      retry(stage, status, failure, after)
    a.Response(a.Release(_), _, _, _, body, _, _) ->
      case document.get(body, "tag_name") {
        document.Str("rust-v" <> version) if version != "" ->
          request(a.Catalog(version, 0))
        _ -> stop("invalid Codex release metadata")
      }
    a.Response(a.Catalog(_, _), _, _, _, body, _, saved) -> {
      let models = document.array(body, "models")
      let entries = reverse(models, [])
      rows(entries, saved, [], 0, 0)
    }
    a.Stored(a.Report(message), _) -> a.notice(message)
    _ -> a.Done
  }
}
