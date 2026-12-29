import pank/chat as c
import pank/list

fn card(item) {
  case item {
    c.CallCard(label, _, c.Live(_, [c.IndexedLiveOp(_, operation), ..])) -> {
      let state = case operation {
        c.OpRunning(_) -> "running"
        c.OpSettled(_, c.OpError) -> "error"
        c.OpSettled(_, _) -> "settled"
      }
      c.Column([
        c.Fill(c.Style("panel", c.Text("Live layout / " <> label))),
        c.Text(label <> " / " <> state),
        c.Highlight("scheme", "(define live 1)"),
      ])
    }
    _ -> c.Empty
  }
}

pub fn render(data: c.ToolsSnapshot) {
  c.ToolsOutput(
    c.ToolPanel("Custom tools", "Close", "Empty", 2, 1),
    list.map(data.items, card),
  )
}
