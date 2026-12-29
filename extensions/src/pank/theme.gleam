pub type Attribute {
  Foreground(String)
  Background(String)
  Bold
  Italic
  Strike
  Underline
}

pub type Declaration {
  Color(name: String, value: String)
  Target(name: String, style: List(Attribute))
}
