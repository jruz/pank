pub type Scenario(input) {
  Scenario(name: String, input: input)
}

pub fn single(name: String) {
  [Scenario(name, Nil)]
}
