pub type Source {
  Source(name: String, path: String)
}

pub type State {
  Ready(text: String, lines: List(String))
  Missing
  Invalid
}

pub type File {
  File(source: Source, state: State)
}

pub type Fact {
  Unavailable
  Malformed
  Progress(completed: Int, total: Int)
  Text(String)
}

pub type Publication {
  Publication(sources: List(Source), values: List(Fact))
}
