pub type Binding {
  Back
  Backspace
  Bottom
  Cancel
  Chat
  Compact
  ConfirmExit
  Delete
  DeleteLineEnd
  DeleteLineStart
  DeleteWordLeft
  DeleteWordRight
  Down
  End
  Exit
  Full
  Help
  Home
  Ignore
  Insert
  Interrupt
  Left
  MessagesDown
  MessagesUp
  Newline
  PageDown
  PageUp
  Queue
  Right
  Steer
  StopJobs
  StopWorkers
  Submit
  ToggleFocus
  ToggleScreen
  ToggleMouse
  ToggleOutput
  ToggleTurn
  Top
  Up
  WordLeft
  WordRight
  Yank
  PreviousMessage
  NextMessage
  HalfPageUp
  HalfPageDown
  ArmTop
  EditPrompt
}

pub type Shortcut {
  Edit(Binding)
  Consume(Binding)
  Latest(Binding)
  Palette
  OpenPalette
  Command(String)
  Model(String)
  ConsumeModel(String)
  Choose(Int)
}

pub type Condition {
  Key(String)
  Control(Bool)
  Alt(Bool)
  Shift(Bool)
  Character
  Mode(String)
  Streaming
  Armed(String)
  Empty
  Draft(String)
  Prefix(String)
  QuotaPaused
}

pub type Rule(a) {
  Rule(conditions: List(Condition), action: a)
}

pub type Completion {
  Accept
  Complete
  Dismiss
  Next
  Previous
}

pub type Secret {
  Close
  Erase
  Clear
  Remove
  Save
  CopyLink
  OpenBrowser
  Rename
}

pub type Bindings {
  Bindings(
    keys: List(Rule(Shortcut)),
    completion: List(Rule(Completion)),
    secrets: List(Rule(Secret)),
  )
}

pub type Gesture {
  Start
  Extend
  Copy
  CancelSelection
  Jump
}

pub type Pointer {
  Press
  Drag
  Release
}

pub type MouseRule {
  MouseRule(
    event: Pointer,
    left: Bool,
    label: Bool,
    conditions: List(Condition),
    action: Gesture,
  )
}

pub type Mouse {
  Mouse(lines: Int, rules: List(MouseRule))
}
