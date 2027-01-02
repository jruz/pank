import pank/editor
import pank/modal as m

pub type Preset {
  Preset(provider: String, model: String, effort: String, default_effort: Bool)
}

pub type Command {
  Command(
    id: String,
    name: String,
    title: String,
    shortcut: String,
    help: String,
  )
}

pub type Action {
  RunCommand(id: String)
  RunShortcut(shortcut: editor.Shortcut)
}

pub type Item {
  Item(
    command: String,
    title: String,
    shortcut: String,
    help: String,
    action: Action,
  )
}

pub type Provider {
  Provider(name: String, label: String, site: String)
}

pub type Key {
  Key(name: String, saved: Bool, environment: Bool, selected: Bool)
}

pub type Account {
  Account(name: String, email: String, active: Bool, selected: Bool)
}

pub type Panel {
  Closed
  Loading
  Saving
  Failed(String)
  Listing(List(Key), String, Bool)
  Editing(Key, String, String)
  Deleting(Key, String)
  Subscriptions(String, String, String)
  Accounts(String, List(Account), String)
  Logout(String, Account)
  SigningIn(String, String)
  RetryLogin(String, String)
  ReadingAccounts
  UpdatingAccounts
  RenameAccount(String, Account, String, String)
}

pub type Choice {
  Choice(label: String, hint: String, selected: Bool)
}

pub type Menu {
  Hidden
  Finding
  Problem(String)
  Suggestions(List(Choice))
  Palette(String, Int)
}

pub type Facts {
  Facts(
    commands: List(Command),
    presets: List(Preset),
    phase: String,
    frame: String,
    messages: String,
    reading: Bool,
    menu: Menu,
    panel: Panel,
  )
}

pub type Span {
  Span(style: String, text: String)
}

pub type Focus {
  NoFocus
  Focused(Int)
}

pub type Dialog {
  Dialog(modal: m.Modal, focus: Focus, cards: List(List(List(Span))))
}

pub type Selection {
  Unselected
  Selected(Action)
}

pub type View {
  View(
    prefix: String,
    working: List(Span),
    scroll: Span,
    hint: String,
    selection: Selection,
    file_marker: String,
    menu: List(List(Span)),
    providers: List(Provider),
    dialog: Dialog,
  )
}
