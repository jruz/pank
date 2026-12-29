import pank/instructions

pub fn order() -> instructions.Order {
  instructions.Order(
    global: [instructions.Pank, instructions.HomePank, instructions.Codex],
    project: [instructions.DotPank, instructions.DotCodex, instructions.Root],
  )
}

fn contains(items: List(String), target: String) -> Bool {
  case items {
    [] -> False
    [first, ..rest] ->
      case first == target {
        True -> True
        False -> contains(rest, target)
      }
  }
}

fn reverse_acc(items: List(a), acc: List(a)) -> List(a) {
  case items {
    [] -> acc
    [first, ..rest] -> reverse_acc(rest, [first, ..acc])
  }
}

fn render(skill: instructions.Skill) -> instructions.SelectedSkill {
  let tail = case skill.body {
    instructions.Reference -> "\nRead the skill when relevant."
    instructions.Inline(text) -> "\n" <> text
  }
  let prompt =
    "Skill: "
    <> skill.name
    <> " — "
    <> skill.description
    <> "\nPath: "
    <> skill.path
    <> "\nResolve relative references from: "
    <> skill.directory
    <> tail
  instructions.SelectedSkill(path: skill.path, prompt: prompt)
}

fn select(
  rows: List(instructions.Skill),
  seen: List(String),
  acc: List(instructions.SelectedSkill),
) -> List(instructions.SelectedSkill) {
  case rows {
    [] -> acc
    [row, ..rest] ->
      case contains(seen, row.name) {
        True -> select(rest, seen, acc)
        False -> select(rest, [row.name, ..seen], [render(row), ..acc])
      }
  }
}

pub fn skills(
  items: List(instructions.Skill),
  excluded: List(String),
) -> List(instructions.SelectedSkill) {
  let ordered = reverse_acc(items, [])
  select(ordered, excluded, [])
}
