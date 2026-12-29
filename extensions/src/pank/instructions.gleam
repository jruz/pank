pub type Order {
  Order(global: List(String), project: List(String))
}

pub type Body {
  Reference
  Inline(String)
}

pub type Skill {
  Skill(
    name: String,
    description: String,
    path: String,
    directory: String,
    body: Body,
  )
}

pub type SelectedSkill {
  SelectedSkill(path: String, prompt: String)
}
