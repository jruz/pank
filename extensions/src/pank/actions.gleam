import pank/facts

pub type Event {
  Selected(provider: facts.ProviderId, model: facts.ModelId)
  Resized(width: facts.Columns)
}

pub type Effect {
  Select(provider: facts.ProviderId, model: facts.ModelId)
  Shell(command: String)
}
