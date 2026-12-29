import pank/catalog
import pank/config as c

fn bundled() -> List(c.ModelSpec) {
  let low_xhigh = ["low", "medium", "high", "xhigh"]
  let low_high = ["low", "medium", "high"]
  [
    catalog.simple_model("gemini-4-neon", 1_048_576, low_xhigh),
    catalog.simple_model("gemini-4-carbon", 1_048_576, low_high),
    catalog.simple_model("gemini-helium", 1_048_576, low_xhigh),
    catalog.simple_model("gemini-4-hydrogen", 1_048_576, low_xhigh),
    catalog.simple_model("gemini-pro-orchestrator-neon", 1_048_576, low_xhigh),
    catalog.simple_model("gemini-pro-orchestrator", 1_048_576, low_high),
    catalog.simple_model("claude-opus-5-5", 1_000_000, low_high),
    catalog.simple_model("claude-sonnet-5-5", 1_000_000, low_high),
  ]
}

pub fn catalog(saved: List(c.SavedCatalog)) -> c.ProviderCatalog {
  let id = "agy"
  let models = case catalog.saved_for(saved, id) {
    c.Absent -> bundled()
    c.Present(restored) -> restored
  }
  c.ProviderCatalog(
    id: id,
    label: "Antigravity",
    cache_seconds: c.Absent,
    models: models,
  )
}
