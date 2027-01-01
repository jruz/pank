import pank/catalog
import pank/config as c

fn bundled() -> List(c.ModelSpec) {
  let low_max = ["low", "medium", "high", "xhigh", "max"]
  let none_max = ["none", "low", "medium", "high", "xhigh", "max"]
  let none_xhigh = ["none", "low", "medium", "high", "xhigh"]
  let medium_xhigh = ["medium", "high", "xhigh"]
  [
    catalog.simple_model("gpt-6.3-astra", 1_050_000, low_max),
    catalog.simple_model("gpt-6.2-astra", 1_050_000, low_max),
    catalog.simple_model("gpt-6.2-sol", 1_050_000, low_max),
    catalog.simple_model("gpt-6.1-terra", 1_050_000, none_max),
    catalog.simple_model("gpt-6.1-sol", 1_050_000, low_max),
    catalog.simple_model("gpt-6-astra", 1_050_000, low_max),
    catalog.simple_model("gpt-6-sol", 1_050_000, none_max),
    catalog.simple_model("gpt-6-luna", 1_050_000, none_max),
    catalog.simple_model("gpt-5.6-sol", 1_050_000, none_max),
    catalog.simple_model("gpt-5.6-terra", 1_050_000, none_max),
    catalog.simple_model("gpt-5.6-luna", 1_050_000, none_max),
    catalog.simple_model("gpt-5.5", 1_050_000, none_xhigh),
    catalog.simple_model("gpt-5.4", 1_050_000, none_xhigh),
    catalog.simple_model("gpt-5.4-pro", 1_050_000, medium_xhigh),
    catalog.simple_model("gpt-5.4-mini", 400_000, none_xhigh),
    catalog.simple_model("gpt-5.2", 400_000, none_xhigh),
    catalog.simple_model("gpt-5.2-pro", 400_000, medium_xhigh),
  ]
}

pub fn catalog(saved: List(c.SavedCatalog)) -> c.ProviderCatalog {
  let id = "openai"
  let models = case catalog.saved_for(saved, id) {
    c.Absent -> bundled()
    c.Present(restored) -> restored
  }
  c.ProviderCatalog(
    id: id,
    label: "OpenAI (API)",
    cache_seconds: c.Present(3600),
    models: models,
  )
}
