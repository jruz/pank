import pank/commands as c
import providers/codex/commands as codex

pub fn commands() -> List(c.Command) {
  [codex.refresh()]
}
