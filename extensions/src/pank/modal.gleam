pub type Shortcut {
  Select
  Scroll
  Choose
  Focus
  Fullscreen
  Close
  Back
  Cancel
  Help
  Output
  Inclusion
  Run
  EditKey
  DeleteKey
  ConfirmDelete
  Save
  Clear
  ViewLog
  StopJob
  ConfirmStop
  Search
  Find
  Match
  ErrorMatch
  Follow
  Copy
  Open(String)
  Notice(String)
}

pub type Tab {
  Tab(label: String, active: Bool)
}

pub type Hint {
  Hint(key: String, label: String)
}

pub type Modal {
  Modal(title: String, separator: String, tabs: List(Tab), controls: List(Hint))
}

pub fn hint(action: Shortcut) -> Hint {
  case action {
    Select -> Hint("j/k", "select")
    Scroll -> Hint("j/k", "scroll")
    Choose -> Hint("↑↓", "select")
    Focus -> Hint("Tab", "focus")
    Fullscreen -> Hint("f", "fullscreen")
    Close -> Hint("Esc", "close")
    Back -> Hint("Esc", "back")
    Cancel -> Hint("Esc", "cancel")
    Help -> Hint("?", "help")
    Output -> Hint("Space", "output")
    Inclusion -> Hint("Space", "omit or restore")
    Run -> Hint("Enter", "run")
    EditKey -> Hint("Enter", "add/replace")
    DeleteKey -> Hint("Del", "delete")
    ConfirmDelete -> Hint("Enter", "delete")
    Save -> Hint("Enter", "save")
    Clear -> Hint("Ctrl+U", "clear")
    ViewLog -> Hint("Enter", "view log")
    StopJob -> Hint("x", "stop job")
    ConfirmStop -> Hint("y", "stop")
    Search -> Hint("/", "search")
    Find -> Hint("Enter", "search")
    Match -> Hint("n/N", "match")
    ErrorMatch -> Hint("e/E", "error")
    Follow -> Hint("Space", "follow")
    Copy -> Hint("y", "copy")
    Open(command) -> Hint("Enter", command)
    Notice(message) -> Hint("", message)
  }
}

pub fn key(action: Shortcut) -> String {
  case action {
    Output | Inclusion | Follow -> " "
    DeleteKey -> "Delete"
    _ -> hint(action).key
  }
}

pub fn controls(actions: List(Shortcut)) -> List(Hint) {
  case actions {
    [] -> []
    [action, ..rest] -> [hint(action), ..controls(rest)]
  }
}

pub fn view(title: String, actions: List(Shortcut)) -> Modal {
  tabbed(title, [], actions)
}

pub fn picker(title: String, action: Shortcut) -> Modal {
  view(title, [Choose, Focus, action, Close])
}

pub fn tabbed(
  title: String,
  tabs: List(Tab),
  actions: List(Shortcut),
) -> Modal {
  Modal(title, " ── ", tabs, controls(actions))
}
