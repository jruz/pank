import pank/chat
import pank/modal as m
import tool_view

pub fn tools_tabs_share_shortcuts_test() {
  let main = tool_view.panel(chat.MainTools)
  let other = tool_view.panel(chat.SubagentTools)
  assert main.modal.controls == other.modal.controls
  assert main.modal.tabs == [m.Tab("1 Main", True), m.Tab("2 Subagents", False)]
  assert other.modal.tabs
    == [m.Tab("1 Main", False), m.Tab("2 Subagents", True)]
}

pub fn picker_controls_keep_labels_intact_test() {
  let picker = m.picker("Sessions", m.Open("open · session"))
  assert picker.controls
    == [
      m.Hint("↑↓", "select"),
      m.Hint("Tab", "focus"),
      m.Hint("Enter", "open · session"),
      m.Hint("Esc", "close"),
    ]
}
