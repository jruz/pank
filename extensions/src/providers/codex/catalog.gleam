import pank/catalog
import pank/config as c

fn append(first: List(a), second: List(a)) -> List(a) {
  case first {
    [] -> second
    [head, ..tail] -> [head, ..append(tail, second)]
  }
}

fn contains(items: List(String), target: String) -> Bool {
  case items {
    [] -> False
    [head, ..tail] ->
      case head == target {
        True -> True
        False -> contains(tail, target)
      }
  }
}

fn codex_model(
  name: String,
  context: Int,
  effort: String,
  extra: List(String),
  default_tier: c.Optional(String),
) -> c.ModelSpec {
  c.ModelSpec(
    name: name,
    context: c.Present(context),
    maximum: c.Present("872000"),
    default_effort: c.Present(effort),
    levels: append(["low", "medium", "high", "xhigh", "max"], extra),
    default_summary: c.Present("none"),
    summaries: ["none", "auto", "concise", "detailed"],
    default_verbosity: c.Present("low"),
    verbosities: ["low", "medium", "high"],
    default_tier: default_tier,
    tiers: ["priority"],
    fast: c.Present(c.FastMapping(key: "service-tier", value: "priority")),
  )
}

fn with_codex_fast(models: List(c.ModelSpec)) -> List(c.ModelSpec) {
  case models {
    [] -> []
    [spec, ..rest] -> {
      let fast = case contains(spec.tiers, "priority") {
        True -> c.Present(c.FastMapping(key: "service-tier", value: "priority"))
        False -> c.Absent
      }
      [c.ModelSpec(..spec, fast: fast), ..with_codex_fast(rest)]
    }
  }
}

fn bundled() -> List(c.ModelSpec) {
  [
    codex_model(
      "gpt-6.3-astra",
      272_000,
      "low",
      ["ultra", "persistent"],
      c.Absent,
    ),
    codex_model("gpt-6.2-astra", 272_000, "low", ["ultra"], c.Absent),
    codex_model("gpt-6.2-sol", 500_000, "low", ["ultra"], c.Absent),
    c.ModelSpec(
      name: "gpt-reserve",
      context: c.Absent,
      maximum: c.Present("872000"),
      default_effort: c.Absent,
      levels: ["low", "medium", "high", "xhigh", "max"],
      default_summary: c.Absent,
      summaries: [],
      default_verbosity: c.Absent,
      verbosities: [],
      default_tier: c.Absent,
      tiers: [],
      fast: c.Absent,
    ),
    codex_model("gpt-6.1-terra", 500_000, "low", ["ultra"], c.Absent),
    codex_model("gpt-6.1-sol", 500_000, "low", ["ultra"], c.Absent),
    codex_model("gpt-6-astra", 272_000, "low", ["ultra"], c.Absent),
    codex_model(
      "gpt-6-sol",
      272_000,
      "medium",
      ["ultra"],
      c.Present("priority"),
    ),
    codex_model("gpt-6-luna", 272_000, "medium", [], c.Present("priority")),
    codex_model("gpt-5.6-sol", 272_000, "low", ["ultra"], c.Absent),
    codex_model("gpt-5.6-terra", 272_000, "medium", ["ultra"], c.Absent),
    codex_model("gpt-5.6-luna", 272_000, "medium", [], c.Absent),
    codex_model("codex-auto-review", 272_000, "medium", [], c.Absent),
  ]
}

pub fn catalog(saved: List(c.SavedCatalog)) -> c.ProviderCatalog {
  let id = "codex"
  let models = case catalog.saved_for(saved, id) {
    c.Absent -> bundled()
    c.Present(restored) -> with_codex_fast(restored)
  }
  c.ProviderCatalog(
    id: id,
    label: "OpenAI (Subscription)",
    cache_seconds: c.Present(3600),
    models: models,
  )
}
