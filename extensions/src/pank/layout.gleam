pub type Height {
  Auto
  Fill
  Limit(Int)
}

pub type Block {
  Block(name: String, height: Height, gap: Int, visible: Bool)
}

pub type Layout {
  Layout(
    conversation_gap: Int,
    input_padding: Int,
    panel_margin: Int,
    blocks: List(Block),
  )
}

pub type Size {
  Size(width: Int, height: Int)
}

pub type Viewport {
  Initial
  Resized(Size)
}
