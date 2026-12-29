import pank/catalog
import pank/config as c

fn bundled() -> List(c.ModelSpec) {
  let levels = ["none", "low", "high", "max"]
  [
    catalog.simple_model("deepseek-flash", 1_048_576, levels),
    catalog.simple_model("deepseek-v4-pro", 1_048_576, levels),
  ]
}

pub fn catalog(saved: List(c.SavedCatalog)) -> c.ProviderCatalog {
  let id = "deepseek"
  let models = case catalog.saved_for(saved, id) {
    c.Absent -> bundled()
    c.Present(restored) -> restored
  }
  c.ProviderCatalog(
    id: id,
    label: "DeepSeek",
    cache_seconds: c.Present(7200),
    models: models,
  )
}
