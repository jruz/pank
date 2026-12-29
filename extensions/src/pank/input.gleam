import pank/editor

pub type Preset {
  Preset(provider: String, model: String, effort: String, default_effort: Bool)
}

pub type Item {
  Item(
    command: String,
    title: String,
    shortcut: String,
    help: String,
    action: editor.Shortcut,
  )
}

pub type Provider {
  Provider(name: String, label: String, site: String)
}

pub type Key {
  Key(name: String, saved: Bool, environment: Bool, selected: Bool)
}

pub type Panel {
  Closed
  Loading
  Saving
  Failed(String)
  Listing(List(Key), String, Bool)
  Editing(Key, String, String)
  Deleting(Key, String)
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
    presets: List(Preset),
    phase: String,
    frame: String,
    messages: String,
    menu: Menu,
    panel: Panel,
  )
}

pub type Span {
  Span(style: String, text: String)
}

pub type Dialog {
  Dialog(
    title: String,
    help: String,
    horizontal: Int,
    vertical: Int,
    cards: List(List(List(Span))),
  )
}

pub type Selection {
  Unselected
  Selected(editor.Shortcut)
}

pub type View {
  View(
    prefix: String,
    working: List(Span),
    scroll: Span,
    hint: String,
    commands: List(Item),
    selection: Selection,
    file_marker: String,
    menu: List(List(Span)),
    providers: List(Provider),
    dialog: Dialog,
  )
}
