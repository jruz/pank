import pank/sources as s

pub fn sources() -> List(s.Source) {
  [s.Source("plan", "PLAN.md")]
}

fn count(lines: List(String), completed: Int, total: Int) -> s.Fact {
  case lines {
    [] -> s.Progress(completed, total)
    ["- [x]" <> _, ..rest] | ["- [X]" <> _, ..rest] ->
      count(rest, completed + 1, total + 1)
    ["- [ ]" <> _, ..rest] -> count(rest, completed, total + 1)
    [_, ..rest] -> count(rest, completed, total)
  }
}

pub fn publish(file: s.File) -> s.Fact {
  case file.state {
    s.Missing -> s.Unavailable
    s.Invalid | s.Ready(_, []) -> s.Malformed
    s.Ready(_, lines) -> count(lines, 0, 0)
  }
}
