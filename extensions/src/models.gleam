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

fn simple_model(
  name: String,
  context: Int,
  levels: List(String),
) -> c.ModelSpec {
  c.ModelSpec(
    name: name,
    context: c.Present(context),
    maximum: c.Absent,
    default_effort: c.Absent,
    levels: levels,
    default_summary: c.Absent,
    summaries: [],
    default_verbosity: c.Absent,
    verbosities: [],
    default_tier: c.Absent,
    tiers: [],
    fast: c.Absent,
  )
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

fn saved_for(
  saved: List(c.SavedCatalog),
  provider: String,
) -> c.Optional(List(c.ModelSpec)) {
  case saved {
    [] -> c.Absent
    [entry, ..rest] ->
      case entry.provider == provider {
        True -> c.Present(entry.models)
        False -> saved_for(rest, provider)
      }
  }
}

fn provider_models(
  saved: List(c.SavedCatalog),
  provider: String,
  bundled: List(c.ModelSpec),
) -> List(c.ModelSpec) {
  case saved_for(saved, provider) {
    c.Present(restored) ->
      case provider == "codex" {
        True -> with_codex_fast(restored)
        False -> restored
      }
    c.Absent -> bundled
  }
}

fn codex_bundled() -> List(c.ModelSpec) {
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

fn openai_bundled() -> List(c.ModelSpec) {
  let low_max = ["low", "medium", "high", "xhigh", "max"]
  let none_max = ["none", "low", "medium", "high", "xhigh", "max"]
  let none_xhigh = ["none", "low", "medium", "high", "xhigh"]
  let medium_xhigh = ["medium", "high", "xhigh"]
  [
    simple_model("gpt-6.3-astra", 1_050_000, low_max),
    simple_model("gpt-6.2-astra", 1_050_000, low_max),
    simple_model("gpt-6.2-sol", 1_050_000, low_max),
    simple_model("gpt-6.1-terra", 1_050_000, none_max),
    simple_model("gpt-6.1-sol", 1_050_000, low_max),
    simple_model("gpt-6-astra", 1_050_000, low_max),
    simple_model("gpt-6-sol", 1_050_000, none_max),
    simple_model("gpt-6-luna", 1_050_000, none_max),
    simple_model("gpt-5.6-sol", 1_050_000, none_max),
    simple_model("gpt-5.6-terra", 1_050_000, none_max),
    simple_model("gpt-5.6-luna", 1_050_000, none_max),
    simple_model("gpt-5.5", 1_050_000, none_xhigh),
    simple_model("gpt-5.4", 1_050_000, none_xhigh),
    simple_model("gpt-5.4-pro", 1_050_000, medium_xhigh),
    simple_model("gpt-5.4-mini", 400_000, none_xhigh),
    simple_model("gpt-5.2", 400_000, none_xhigh),
    simple_model("gpt-5.2-pro", 400_000, medium_xhigh),
  ]
}

fn deepseek_bundled() -> List(c.ModelSpec) {
  let levels = ["none", "low", "high", "max"]
  [
    simple_model("deepseek-flash", 1_048_576, levels),
    simple_model("deepseek-v4-pro", 1_048_576, levels),
  ]
}

fn claude_bundled() -> List(c.ModelSpec) {
  let levels = ["low", "medium", "high", "xhigh", "max"]
  [
    simple_model("claude-opus-5-6", 1_000_000, levels),
    simple_model("claude-sonnet-5-6", 1_000_000, levels),
    simple_model("claude-haiku-5-5", 1_000_000, levels),
    simple_model("claude-fable-5-2", 1_000_000, levels),
    simple_model("claude-fable-5-1", 1_000_000, levels),
    simple_model("claude-opus-5-5", 1_000_000, levels),
    simple_model("claude-sonnet-5-5", 1_000_000, levels),
    simple_model("claude-opus-5", 1_000_000, levels),
    simple_model("claude-sonnet-5", 1_000_000, levels),
    simple_model("claude-opus-4-8", 1_000_000, levels),
  ]
}

fn agy_bundled() -> List(c.ModelSpec) {
  let low_xhigh = ["low", "medium", "high", "xhigh"]
  let low_high = ["low", "medium", "high"]
  [
    simple_model("gemini-4-neon", 1_048_576, low_xhigh),
    simple_model("gemini-4-carbon", 1_048_576, low_high),
    simple_model("gemini-helium", 1_048_576, low_xhigh),
    simple_model("gemini-4-hydrogen", 1_048_576, low_xhigh),
    simple_model("gemini-pro-orchestrator-neon", 1_048_576, low_xhigh),
    simple_model("gemini-pro-orchestrator", 1_048_576, low_high),
    simple_model("claude-opus-5-5", 1_000_000, low_high),
    simple_model("claude-sonnet-5-5", 1_000_000, low_high),
  ]
}

fn merge(
  bundled: List(c.ProviderCatalog),
  custom: List(c.ProviderCatalog),
) -> List(c.ProviderCatalog) {
  case custom {
    [] -> bundled
    [entry, ..rest] -> {
      let updated = replace(bundled, entry)
      merge(updated, rest)
    }
  }
}

fn replace(
  entries: List(c.ProviderCatalog),
  override: c.ProviderCatalog,
) -> List(c.ProviderCatalog) {
  case entries {
    [] -> [override]
    [entry, ..rest] ->
      case entry.id == override.id, override.models {
        False, _ -> [entry, ..replace(rest, override)]
        True, [] -> [
          c.ProviderCatalog(..override, models: entry.models),
          ..rest
        ]
        True, _ -> [override, ..rest]
      }
  }
}

pub fn providers(
  saved: List(c.SavedCatalog),
  custom: List(c.ProviderCatalog),
) -> List(c.ProviderCatalog) {
  let codex_defaults = codex_bundled()
  let openai_defaults = openai_bundled()
  let deepseek_defaults = deepseek_bundled()
  let claude_defaults = claude_bundled()
  let agy_defaults = agy_bundled()
  let codex = provider_models(saved, "codex", codex_defaults)
  let openai = provider_models(saved, "openai", openai_defaults)
  let deepseek = provider_models(saved, "deepseek", deepseek_defaults)
  let claude = provider_models(saved, "claude", claude_defaults)
  let agy = provider_models(saved, "agy", agy_defaults)
  let bundled = [
    c.ProviderCatalog(
      id: "codex",
      label: "Codex",
      cache_seconds: c.Present(3600),
      models: codex,
    ),
    c.ProviderCatalog(
      id: "openai",
      label: "OpenAI",
      cache_seconds: c.Present(3600),
      models: openai,
    ),
    c.ProviderCatalog(
      id: "deepseek",
      label: "DeepSeek",
      cache_seconds: c.Present(7200),
      models: deepseek,
    ),
    c.ProviderCatalog(
      id: "claude",
      label: "Claude",
      cache_seconds: c.Present(3600),
      models: claude,
    ),
    c.ProviderCatalog(
      id: "agy",
      label: "Antigravity",
      cache_seconds: c.Absent,
      models: agy,
    ),
  ]
  merge(bundled, custom)
}

fn length(items: List(a), count: Int) -> Int {
  case items {
    [] -> count
    [_, ..tail] -> length(tail, count + 1)
  }
}

fn find_preset(
  presets: List(c.ConfiguredPreset),
  target: c.ConfiguredPreset,
  index: Int,
) -> c.Optional(Int) {
  case presets {
    [] -> c.Absent
    [head, ..tail] ->
      case head == target {
        True -> c.Present(index)
        False -> find_preset(tail, target, index + 1)
      }
  }
}

fn find_provider(
  catalog: List(c.ProviderCatalog),
  id: String,
) -> c.Optional(c.ProviderCatalog) {
  case catalog {
    [] -> c.Absent
    [head, ..tail] ->
      case head.id == id {
        True -> c.Present(head)
        False -> find_provider(tail, id)
      }
  }
}

fn find_model(
  models: List(c.ModelSpec),
  name: String,
) -> c.Optional(c.ModelSpec) {
  case models {
    [] -> c.Absent
    [head, ..tail] ->
      case head.name == name {
        True -> c.Present(head)
        False -> find_model(tail, name)
      }
  }
}

fn lookup_model(
  catalog: List(c.ProviderCatalog),
  provider: String,
  model: String,
) -> c.Optional(c.ModelSpec) {
  case find_provider(catalog, provider) {
    c.Absent -> c.Absent
    c.Present(found) -> find_model(found.models, model)
  }
}

fn next_in_cycle(
  items: List(String),
  current: String,
  first: String,
) -> String {
  case items {
    [] -> first
    [head] ->
      case head == current {
        True -> first
        False -> first
      }
    [head, next, ..tail] ->
      case head == current {
        True -> next
        False -> next_in_cycle([next, ..tail], current, first)
      }
  }
}

fn next_preset_index(
  presets: List(c.ConfiguredPreset),
  current: c.ConfiguredPreset,
  total: Int,
) -> Int {
  case find_preset(presets, current, 0) {
    c.Present(index) ->
      case index + 1 < total {
        True -> index + 1
        False -> 0
      }
    c.Absent -> 0
  }
}

pub fn select(
  action: c.SelectionAction,
  presets: List(c.ConfiguredPreset),
  current: c.ConfiguredPreset,
  thinking: c.Optional(String),
  catalog: List(c.ProviderCatalog),
) -> c.SelectionOutcome {
  case action {
    c.ChoosePreset(index) -> {
      let total = length(presets, 0)
      case index >= 0 && index < total {
        True -> c.SelectPreset(index: index)
        False -> c.RejectSelection(reason: "Preset is no longer configured")
      }
    }
    c.CyclePreset -> {
      let total = length(presets, 0)
      case total == 0 {
        True -> c.RejectSelection(reason: "No presets configured")
        False -> {
          let next = next_preset_index(presets, current, total)
          c.SelectPreset(index: next)
        }
      }
    }
    c.CycleThinking ->
      case lookup_model(catalog, current.provider, current.model) {
        c.Absent ->
          c.RejectSelection(
            reason: "unknown model " <> current.provider <> "/" <> current.model,
          )
        c.Present(spec) ->
          case spec.levels {
            [] ->
              c.RejectSelection(
                reason: "no reasoning levels for "
                <> current.provider
                <> "/"
                <> current.model,
              )
            [first, ..] -> {
              let active = case thinking {
                c.Present(level) -> level
                c.Absent -> current.effort
              }
              let next = next_in_cycle(spec.levels, active, first)
              c.SelectThinking(level: next)
            }
          }
      }
    c.ToggleFast ->
      case lookup_model(catalog, current.provider, current.model) {
        c.Present(spec) ->
          case spec.fast {
            c.Present(mapping) ->
              c.ToggleSetting(
                key: mapping.key,
                value: mapping.value,
                on_notice: "Fast on",
                off_notice: "Fast off",
              )
            c.Absent ->
              c.RejectSelection(
                reason: "Fast unavailable for "
                <> current.model
                <> ". Remove (fast #t) or choose a supported model.",
              )
          }
        c.Absent ->
          c.RejectSelection(
            reason: "Fast unavailable for "
            <> current.model
            <> ". Remove (fast #t) or choose a supported model.",
          )
      }
    c.FastUsage -> c.RejectSelection(reason: "Use /fast without arguments")
  }
}
