import pank/panel
import pank/sources

pub fn subscriptions() -> List(String) {
  ["pulse.beat"]
}

pub fn render(data: panel.Snapshot) -> List(List(panel.Span)) {
  case data.published {
    [panel.Fact(_, sources.Text(value))] -> [[panel.Plain(" Pulse: " <> value)]]
    _ -> []
  }
}
