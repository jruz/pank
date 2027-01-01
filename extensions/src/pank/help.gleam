import pank/modal as m

pub type Shortcut {
  Shortcut(key: String, description: String)
}

pub type Section {
  Section(title: String, shortcuts: List(Shortcut))
}

pub type View {
  View(modal: m.Modal, empty: String, key_column: Int, sections: List(Section))
}
