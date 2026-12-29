pub type Shortcut {
  Shortcut(key: String, description: String)
}

pub type Section {
  Section(title: String, shortcuts: List(Shortcut))
}

pub type View {
  View(
    title: String,
    help: String,
    empty: String,
    horizontal: Int,
    vertical: Int,
    key_column: Int,
    sections: List(Section),
  )
}
