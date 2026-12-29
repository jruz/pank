import pank/config as c
import providers/registry/catalog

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
  let bundled = catalog.providers(saved)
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
