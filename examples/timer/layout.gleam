import pank/layout as l

pub fn render(_viewport: l.Viewport) -> l.Layout {
  l.Layout(conversation_gap: 1, input_padding: 1, panel_margin: 0, blocks: [
    l.Block("conversation", l.Fill, 0, True),
    l.Block("messages", l.Limit(10), 1, True),
    l.Block("activityline", l.Auto, 1, True),
    l.Block("beat", l.Auto, 0, True),
    l.Block("input", l.Auto, 0, True),
    l.Block("statusline", l.Auto, 0, True),
  ])
}
