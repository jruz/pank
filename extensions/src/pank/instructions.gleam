pub type GlobalSource {
  Pank
  HomePank
  Codex
}

pub type ProjectSource {
  DotPank
  DotCodex
  Root
}

pub type Order {
  Order(global: List(GlobalSource), project: List(ProjectSource))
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
