import pank/chat as c
import pank/list
import pank/status as s

pub fn reply(
  blocks: List(c.MarkdownBlock),
  elapsed_minutes: s.Optional(Int),
) -> c.Node {
  let content = markdown(blocks)
  case elapsed_minutes {
    s.Present(minutes) if minutes >= 5 -> {
      let age = c.Text("Last reply " <> s.elapsed_age(minutes))
      c.Column([content, c.Target("chat.quote", age)])
    }
    _ -> content
  }
}

pub fn response(_width: Int) -> c.ResponseFrame {
  c.ResponseFrame(panel: True, horizontal: 2, vertical: 1, highlight: True)
}

fn inline(node: c.Inline) -> c.Node {
  case node {
    c.Plain(text) -> c.Text(text)
    c.Bold(items) -> c.Target("chat.bold", prose(items))
    c.Italic(items) -> c.Target("chat.italic", prose(items))
    c.Strike(text) -> c.Target("chat.strike", c.Text(text))
    c.InlineCode(text) -> c.Target("chat.inline_code", c.Text(text))
    c.Url(url) -> c.Hyperlink(url, c.Target("chat.link", c.Text(url)))
    c.Link(label, url) ->
      c.Hyperlink(
        url,
        c.Row([
          c.Target("chat.link_label", c.Text(label)),
          c.Text(" → "),
          c.Target("chat.link", c.Text(url)),
        ]),
      )
  }
}

fn prose(items: List(c.Inline)) -> c.Node {
  c.Row(list.map(items, inline))
}

fn block(node: c.MarkdownBlock) -> c.Node {
  case node {
    c.Heading(level, content) -> {
      let target = case level {
        1 -> "chat.heading"
        _ -> "chat.subheading"
      }
      c.Target(target, prose(content))
    }
    c.Item(indent, content) ->
      c.Row([
        c.Text(indent),
        c.Target("chat.bullet", c.Text("• ")),
        prose(content),
      ])
    c.Quote(content) ->
      c.Target("chat.quote", c.Row([c.Text("│ "), prose(content)]))
    c.CodeOpen(language) ->
      case language {
        "" -> c.Empty
        _ ->
          c.Fill(c.Target(
            "chat.code.background",
            c.Target("chat.code.language", c.Text(language)),
          ))
      }
    c.CodeLine(language, code) ->
      c.Fill(c.Target(
        "chat.code.background",
        c.Target("syntax.text", c.Highlight(language, code)),
      ))
    c.CodeClose -> c.Empty
    c.Table(rows) ->
      c.Grid(
        minimum: 28,
        bar: " │ ",
        rule: "─",
        cross: "─┼─",
        end: ": ",
        rows: list.map(rows, fn(row) { list.map(row, prose) }),
      )
    c.Paragraph(content) -> prose(content)
  }
}

pub fn markdown(blocks: List(c.MarkdownBlock)) -> c.Node {
  c.Column(list.map(blocks, block))
}
