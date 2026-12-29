import pank/sources as s

pub fn sources() -> List(s.Source) {
  []
}

pub fn publish(_file: s.File) -> s.Fact {
  s.Unavailable
}
