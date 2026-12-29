import pank/chat as c
import pank/list

fn rows(target: String, lines: List(String)) -> List(c.MessageRow) {
  list.map(lines, fn(line) { c.MessageRow(target: target, text: line) })
}

pub fn render(data: c.MessagesSnapshot) -> List(c.MessageRow) {
  let hints = rows("messages.hint", data.hints)
  let errors = rows("messages.error", data.errors)
  let feedback = rows("messages.hint", data.feedback)
  let with_errors = list.append(errors, feedback)
  let copied = rows("messages.copied", data.copied)
  let notices = list.append(copied, with_errors)
  list.append(hints, notices)
}
