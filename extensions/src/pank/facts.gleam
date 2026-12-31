pub opaque type ProviderId {
  ProviderId(String)
}

pub opaque type ModelId {
  ModelId(String)
}

pub opaque type Columns {
  Columns(Int)
}

pub type Facts {
  Facts(provider: ProviderId, model: ModelId, width: Columns)
}

pub fn provider_name(id: ProviderId) -> String {
  let ProviderId(name) = id
  name
}

pub fn model_name(id: ModelId) -> String {
  let ModelId(name) = id
  name
}

pub fn columns(width: Columns) -> Int {
  let Columns(count) = width
  count
}

pub fn sample() {
  Facts(ProviderId("provider"), ModelId("model"), Columns(80))
}
