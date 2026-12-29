import pank/config as c

pub fn simple_model(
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

pub fn saved_for(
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
