import pank/catalog
import pank/config as c

fn bundled() -> List(c.ModelSpec) {
  let levels = ["low", "medium", "high", "xhigh", "max"]
  [
    catalog.simple_model("claude-opus-5-6", 1_000_000, levels),
    catalog.simple_model("claude-sonnet-5-6", 1_000_000, levels),
    catalog.simple_model("claude-haiku-5-5", 1_000_000, levels),
    catalog.simple_model("claude-fable-5-2", 1_000_000, levels),
    catalog.simple_model("claude-fable-5-1", 1_000_000, levels),
    catalog.simple_model("claude-opus-5-5", 1_000_000, levels),
    catalog.simple_model("claude-sonnet-5-5", 1_000_000, levels),
    catalog.simple_model("claude-opus-5", 1_000_000, levels),
    catalog.simple_model("claude-sonnet-5", 1_000_000, levels),
    catalog.simple_model("claude-opus-4-8", 1_000_000, levels),
  ]
}

pub fn catalog(saved: List(c.SavedCatalog)) -> c.ProviderCatalog {
  let id = "claude"
  let models = case catalog.saved_for(saved, id) {
    c.Absent -> bundled()
    c.Present(restored) -> restored
  }
  c.ProviderCatalog(
    id: id,
    label: "Claude",
    cache_seconds: c.Present(3600),
    models: models,
  )
}
