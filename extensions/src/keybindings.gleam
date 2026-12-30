import pank/editor as e

fn edit(key: String, action: e.Binding) -> e.Rule(e.Shortcut) {
  e.Rule([e.Key(key)], e.Edit(action))
}

fn ctrl(key: String, action: e.Binding) -> e.Rule(e.Shortcut) {
  e.Rule([e.Key(key), e.Control(True)], e.Edit(action))
}

fn alt(key: String, action: e.Binding) -> e.Rule(e.Shortcut) {
  e.Rule([e.Key(key), e.Alt(True)], e.Edit(action))
}

fn completion(key: String, action: e.Completion) -> e.Rule(e.Completion) {
  e.Rule([e.Key(key), e.Shift(False), e.Alt(False), e.Control(False)], action)
}

fn scroll(mode: String, rest: List(e.Rule(e.Shortcut))) {
  [
    e.Rule([e.Mode(mode), e.Key("Up")], e.Edit(e.Up)),
    e.Rule([e.Mode(mode), e.Key("Down")], e.Edit(e.Down)),
    e.Rule([e.Mode(mode), e.Key("PageUp")], e.Edit(e.PageUp)),
    e.Rule([e.Mode(mode), e.Key("PageDown")], e.Edit(e.PageDown)),
    e.Rule([e.Mode(mode), e.Key("Home")], e.Edit(e.Top)),
    e.Rule([e.Mode(mode), e.Key("End")], e.Edit(e.Bottom)),
    ..rest
  ]
}

fn search(mode: String, close: e.Binding, rest: List(e.Rule(e.Shortcut))) {
  [
    e.Rule([e.Mode(mode), e.Key("Esc")], e.Edit(close)),
    e.Rule([e.Mode(mode), e.Key("Enter")], e.Edit(e.Submit)),
    e.Rule([e.Mode(mode), e.Key("Backspace")], e.Edit(e.Backspace)),
    e.Rule(
      [e.Mode(mode), e.Control(True), e.Key("u")],
      e.Edit(e.DeleteLineStart),
    ),
    e.Rule(
      [e.Mode(mode), e.Control(True), e.Key("w")],
      e.Edit(e.DeleteWordLeft),
    ),
    e.Rule(
      [e.Mode(mode), e.Character, e.Control(False), e.Alt(False)],
      e.Edit(e.Insert),
    ),
    ..scroll(mode, [e.Rule([e.Mode(mode)], e.Edit(e.Ignore)), ..rest])
  ]
}

fn editing() {
  [
    e.Rule(
      [e.Key("?"), e.Control(False), e.Alt(False), e.Empty],
      e.Edit(e.Help),
    ),
    e.Rule([e.Key("Esc"), e.QuotaPaused], e.Edit(e.Cancel)),
    e.Rule([e.Key("Esc"), e.Armed("workers")], e.Edit(e.StopWorkers)),
    e.Rule([e.Key("Esc"), e.Armed("jobs")], e.Edit(e.StopJobs)),
    edit("Esc", e.Interrupt),
    ctrl("Home", e.Top),
    ctrl("End", e.Bottom),
    alt("PageUp", e.MessagesUp),
    alt("PageDown", e.MessagesDown),
    edit("PageUp", e.PageUp),
    edit("PageDown", e.PageDown),
    ctrl("j", e.Newline),
    ctrl("a", e.Home),
    ctrl("e", e.End),
    ctrl("w", e.DeleteWordLeft),
    ctrl("u", e.DeleteLineStart),
    ctrl("k", e.DeleteLineEnd),
    ctrl("y", e.Yank),
    alt("b", e.WordLeft),
    alt("f", e.WordRight),
    alt("d", e.DeleteWordRight),
    alt("Enter", e.Newline),
    e.Rule([e.Key("Enter"), e.Shift(True)], e.Edit(e.Newline)),
    e.Rule([e.Key("Enter"), e.Draft("")], e.Edit(e.Ignore)),
    e.Rule(
      [e.Key("Enter"), e.Mode("chat"), e.Draft("/fast")],
      e.ConsumeModel("fast"),
    ),
    e.Rule(
      [e.Key("Enter"), e.Mode("chat"), e.Prefix("/fast ")],
      e.Model("fast-usage"),
    ),
    e.Rule([e.Key("Enter"), e.Mode("chat"), e.Draft("/palette")], e.OpenPalette),
    e.Rule([e.Key("Enter"), e.Draft("/tools 0")], e.Consume(e.Chat)),
    e.Rule([e.Key("Enter"), e.Draft("/tools")], e.Consume(e.Compact)),
    e.Rule([e.Key("Enter"), e.Draft("/tools 1")], e.Consume(e.Compact)),
    e.Rule([e.Key("Enter"), e.Draft("/tools 2")], e.Consume(e.Full)),
    e.Rule(
      [e.Key("Enter"), e.Draft("/toggle-tools"), e.Mode("chat")],
      e.Consume(e.Compact),
    ),
    e.Rule([e.Key("Enter"), e.Draft("/toggle-tools")], e.Consume(e.Chat)),
    e.Rule(
      [e.Key("Enter"), e.Streaming, e.Draft("/compact")],
      e.Latest(e.Queue),
    ),
    e.Rule([e.Key("Enter"), e.QuotaPaused, e.Draft("")], e.Edit(e.Ignore)),
    e.Rule([e.Key("Enter"), e.Streaming], e.Latest(e.Steer)),
    e.Rule([e.Key("Enter"), e.Prefix("/")], e.Edit(e.Submit)),
    e.Rule([e.Key("Enter")], e.Latest(e.Submit)),
    edit("Up", e.Up),
    edit("Down", e.Down),
    edit("Left", e.Left),
    edit("Right", e.Right),
    edit("Home", e.Home),
    edit("End", e.End),
    edit("Backspace", e.Backspace),
    edit("Delete", e.Delete),
    e.Rule([e.Character, e.Control(False)], e.Edit(e.Insert)),
    e.Rule([], e.Edit(e.Ignore)),
  ]
}

fn tools(mode: String, rest: List(e.Rule(e.Shortcut))) {
  [
    e.Rule([e.Mode(mode), e.Key("Esc")], e.Edit(e.Chat)),
    e.Rule(
      [e.Mode(mode), e.Key("?"), e.Control(False), e.Alt(False)],
      e.Edit(e.Help),
    ),
    ..scroll(mode, rest)
  ]
}

fn overlays() {
  let keys = editing()
  let full = tools("full", keys)
  let editor = tools("compact", full)
  let sessions = search("sessions", e.Chat, editor)
  let context =
    scroll("context", [
      e.Rule([e.Mode("context")], e.Edit(e.Ignore)),
      ..sessions
    ])
  let help =
    scroll("help", [e.Rule([e.Mode("help")], e.Edit(e.Ignore)), ..context])
  [
    e.Rule([e.Key("Esc"), e.Mode("help")], e.Edit(e.Back)),
    e.Rule([e.Key("Esc"), e.Mode("context")], e.Edit(e.Chat)),
    e.Rule([e.Key("?"), e.Mode("context")], e.Edit(e.Help)),
    e.Rule([e.Key(" "), e.Mode("context")], e.Edit(e.ToggleTurn)),
    e.Rule([e.Key("Enter"), e.Mode("context")], e.Edit(e.ToggleTurn)),
    ..help
  ]
}

fn shortcuts() {
  [
    e.Rule([e.Key(" "), e.Mode("chat"), e.Control(True)], e.Palette),
    e.Rule([e.Key("c"), e.Control(True), e.Streaming], e.Edit(e.Cancel)),
    e.Rule([e.Key("c"), e.Control(True), e.Armed("true")], e.Edit(e.Exit)),
    ctrl("c", e.ConfirmExit),
    e.Rule([e.Key("BackTab")], e.Model("thinking")),
    e.Rule([e.Key("Tab"), e.Shift(True)], e.Model("thinking")),
    e.Rule([e.Key("p"), e.Control(True)], e.Model("preset")),
    e.Rule([e.Key("o"), e.Control(True), e.Mode("help")], e.Edit(e.Ignore)),
    e.Rule([e.Key("o"), e.Control(True), e.Mode("context")], e.Edit(e.Ignore)),
    e.Rule([e.Key("o"), e.Control(True), e.Mode("sessions")], e.Edit(e.Ignore)),
    ctrl("o", e.ToggleOutput),
    e.Rule([e.Key("1"), e.Control(True), e.Mode("compact")], e.Edit(e.Chat)),
    ctrl("1", e.Compact),
    e.Rule([e.Key("2"), e.Control(True), e.Mode("full")], e.Edit(e.Chat)),
    ctrl("2", e.Full),
    alt("m", e.ToggleMouse),
    e.Rule([e.Key("o"), e.Alt(True), e.Mode("chat")], e.Edit(e.Compact)),
    e.Rule([e.Key("o"), e.Alt(True), e.Mode("help")], e.Edit(e.Compact)),
    alt("o", e.Chat),
    ..overlays()
  ]
}

pub fn bindings() -> e.Bindings {
  let rest = shortcuts()
  e.Bindings(
    keys: search("palette", e.Back, rest),
    completion: [
      completion("Up", e.Previous),
      completion("Down", e.Next),
      completion("Enter", e.Accept),
      completion("Tab", e.Complete),
      completion("Esc", e.Dismiss),
    ],
    secrets: [
      e.Rule([e.Key("Esc")], e.Close),
      e.Rule([e.Key("c"), e.Control(True)], e.Close),
      e.Rule([e.Key("Enter")], e.Save),
      e.Rule([e.Key("Delete")], e.Remove),
      e.Rule([e.Key("Up")], e.Above),
      e.Rule([e.Key("Down")], e.Below),
      e.Rule([e.Key("Backspace")], e.Erase),
      e.Rule([e.Key("u"), e.Control(True)], e.Clear),
    ],
  )
}
