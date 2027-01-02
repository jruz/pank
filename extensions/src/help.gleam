import pank/help as h
import pank/modal as m

pub fn render() -> h.View {
  h.View(
    modal: m.view("Help · Keyboard shortcuts", [m.Scroll, m.Fullscreen, m.Back]),
    empty: "No shortcuts",
    key_column: 24,
    sections: [
      h.Section("Any view", [
        h.Shortcut("Ctrl+1", "Show or hide main tools"),
        h.Shortcut("Ctrl+2", "Show or hide subagent tools"),
        h.Shortcut("Alt+O", "Show main tools or return to chat"),
        h.Shortcut("Ctrl+P", "Next model preset"),
        h.Shortcut("Alt+Up, Alt+Down", "Raise or lower thinking level"),
        h.Shortcut("Alt+M", "Toggle mouse capture"),
        h.Shortcut(
          "Ctrl+C",
          "Cancel the reply, or exit when pressed twice while idle",
        ),
      ]),
      h.Section("Conversation", [
        h.Shortcut("Shift+Tab", "Read latest reply or return to input"),
        h.Shortcut("k, j", "Previous or next message"),
        h.Shortcut("K, J", "Scroll one line up or down"),
        h.Shortcut("Ctrl+U, Ctrl+D", "Scroll half a page"),
        h.Shortcut("gg, G", "First or last message"),
        h.Shortcut("e", "Edit your prompt and fork on submit"),
        h.Shortcut("Esc", "Return to input"),
      ]),
      h.Section("Chat", [
        h.Shortcut("Ctrl+Space", "Open the command palette"),
        h.Shortcut("?", "Open this help from an empty draft"),
        h.Shortcut("Tab", "Complete the highlighted command or file"),
        h.Shortcut("Enter", "Complete, or run a command without arguments"),
        h.Shortcut("Enter", "Send, or steer a running reply"),
        h.Shortcut("Shift+Enter, Ctrl+J", "Insert a new line"),
        h.Shortcut("Esc", "Interrupt, then stop background jobs or subagents"),
        h.Shortcut("PgUp, PgDn", "Scroll the conversation"),
        h.Shortcut(
          "Ctrl+Home, Ctrl+End",
          "Jump to the oldest or latest message",
        ),
        h.Shortcut("Click the scroll label", "Jump to the latest message"),
        h.Shortcut("Alt+PgUp, Alt+PgDn", "Scroll notifications"),
      ]),
      h.Section("Draft", [
        h.Shortcut("Ctrl+A, Ctrl+E", "Move to the line start or end"),
        h.Shortcut("Alt+B, Alt+F", "Move one word left or right"),
        h.Shortcut("Ctrl+W, Alt+D", "Delete the word to the left or right"),
        h.Shortcut("Ctrl+U, Ctrl+K", "Delete to the line start or end"),
        h.Shortcut("Ctrl+Y", "Paste the last deletion"),
      ]),
      h.Section("Main tools and subagents", [
        h.Shortcut("?", "Open this help"),
        h.Shortcut("1 / 2", "Main / subagent tools"),
        h.Shortcut("Space, Ctrl+O", "Show or hide output"),
        h.Shortcut("Up, Down, PgUp, PgDn", "Scroll"),
        h.Shortcut("Home, End", "Jump to the top or bottom"),
        h.Shortcut("Esc", "Return to chat"),
      ]),
      h.Section("Context manager", [
        h.Shortcut("Up, Down, PgUp, PgDn", "Select a turn"),
        h.Shortcut("Home, End", "Select the first or last turn"),
        h.Shortcut("Space, Enter", "Omit or restore the turn"),
        h.Shortcut("Esc", "Return to chat"),
      ]),
      h.Section("Session picker", [
        h.Shortcut("Any text", "Filter by message or session ID"),
        h.Shortcut("Ctrl+W, Ctrl+U", "Delete a word or the whole filter"),
        h.Shortcut("Up, Down, PgUp, PgDn", "Select a session"),
        h.Shortcut("Home, End", "Select the newest or oldest session"),
        h.Shortcut("Enter", "Open the session"),
        h.Shortcut("Esc", "Keep the current session"),
      ]),
      h.Section("Help", [
        h.Shortcut("Up, Down, PgUp, PgDn", "Scroll"),
        h.Shortcut("Home, End", "Jump to the top or bottom"),
        h.Shortcut("Esc", "Return to the previous view"),
      ]),
    ],
  )
}
