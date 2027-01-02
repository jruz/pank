import pank/editor as e
import pank/modal as m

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

fn list_key(mode: String, key: String, binding: e.Binding) {
  e.Rule(
    [e.Mode(mode), e.Key(key), e.Control(False), e.Alt(False)],
    e.Edit(binding),
  )
}

fn scroll(mode: String, rest: List(e.Rule(e.Shortcut))) {
  let fullscreen = m.key(m.Fullscreen)
  [
    list_key(mode, "k", e.Up),
    list_key(mode, "j", e.Down),
    list_key(mode, fullscreen, e.ToggleScreen),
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
  let focus = m.key(m.Focus)
  let escape = m.key(m.Close)
  let submit = m.key(m.Run)
  let list = mode <> "-list"
  [
    list_key(mode, focus, e.ToggleFocus),
    list_key(list, focus, e.ToggleFocus),
    list_key(list, escape, close),
    list_key(list, submit, e.Submit),
    ..scroll(list, [
      e.Rule([e.Mode(list)], e.Edit(e.Ignore)),
      ..query(mode, close, rest)
    ])
  ]
}

fn query(mode: String, close: e.Binding, rest: List(e.Rule(e.Shortcut))) {
  [
    e.Rule([e.Mode(mode), e.Key(m.key(m.Close))], e.Edit(close)),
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
    e.Rule([e.Key("Enter"), e.Mode("fork")], e.Edit(e.Submit)),
    e.Rule(
      [e.Key("Enter"), e.Mode("chat"), e.Draft("/fast")],
      e.ConsumeModel("fast"),
    ),
    e.Rule(
      [e.Key("Enter"), e.Mode("chat"), e.Prefix("/fast ")],
      e.Model("fast-usage"),
    ),
    e.Rule([e.Key("Enter"), e.Mode("chat"), e.Draft("/palette")], e.OpenPalette),
    e.Rule(
      [e.Key("Enter"), e.Draft("/tools"), e.Mode("chat")],
      e.Consume(e.Compact),
    ),
    e.Rule([e.Key("Enter"), e.Draft("/tools")], e.Consume(e.Chat)),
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
  let output = m.key(m.Output)
  [
    list_key(mode, "1", e.Compact),
    list_key(mode, "2", e.Full),
    list_key(mode, output, e.ToggleOutput),
    e.Rule([e.Mode(mode), e.Key(m.key(m.Close))], e.Edit(e.Chat)),
    e.Rule(
      [e.Mode(mode), e.Key(m.key(m.Help)), e.Control(False), e.Alt(False)],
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
    e.Rule([e.Key(m.key(m.Back)), e.Mode("help")], e.Edit(e.Back)),
    e.Rule([e.Key(m.key(m.Close)), e.Mode("context")], e.Edit(e.Chat)),
    e.Rule([e.Key(m.key(m.Help)), e.Mode("context")], e.Edit(e.Help)),
    e.Rule([e.Key(m.key(m.Inclusion)), e.Mode("context")], e.Edit(e.ToggleTurn)),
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
    e.Rule([e.Key("Up"), e.Alt(True)], e.Model("thinking-up")),
    e.Rule([e.Key("Down"), e.Alt(True)], e.Model("thinking-down")),
    e.Rule([e.Mode("chat"), e.Key("BackTab")], e.Edit(e.ToggleFocus)),
    e.Rule([e.Mode("chat"), e.Key("Tab"), e.Shift(True)], e.Edit(e.ToggleFocus)),
    list_key("fork", "Esc", e.Back),
    list_key("reading", "Esc", e.ToggleFocus),
    list_key("reading", "BackTab", e.ToggleFocus),
    e.Rule(
      [e.Mode("reading"), e.Key("Tab"), e.Shift(True)],
      e.Edit(e.ToggleFocus),
    ),
    list_key("reading", "k", e.PreviousMessage),
    list_key("reading", "j", e.NextMessage),
    list_key("reading", "J", e.Down),
    list_key("reading", "K", e.Up),
    list_key("reading", "e", e.EditPrompt),
    e.Rule([e.Mode("reading"), e.Key("g"), e.Armed("top")], e.Edit(e.Top)),
    list_key("reading", "g", e.ArmTop),
    list_key("reading", "G", e.Bottom),
    e.Rule(
      [e.Mode("reading"), e.Control(True), e.Key("u")],
      e.Edit(e.HalfPageUp),
    ),
    e.Rule(
      [e.Mode("reading"), e.Control(True), e.Key("d")],
      e.Edit(e.HalfPageDown),
    ),
    list_key("reading", "Up", e.Up),
    list_key("reading", "Down", e.Down),
    list_key("reading", "PageUp", e.PageUp),
    list_key("reading", "PageDown", e.PageDown),
    e.Rule([e.Mode("reading")], e.Edit(e.Ignore)),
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
  let palette = search("palette", e.Back, rest)
  e.Bindings(
    keys: scroll("list", palette),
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
      e.Rule([e.Mode("subscriptions"), e.Key("d")], e.Remove),
      e.Rule([e.Mode("subscriptions"), e.Key("r")], e.Rename),
      e.Rule([e.Mode("subscriptions"), e.Key("o")], e.OpenBrowser),
      e.Rule([e.Mode("subscriptions"), e.Key("c")], e.CopyLink),
      e.Rule([e.Key("Backspace")], e.Erase),
      e.Rule([e.Key("u"), e.Control(True)], e.Clear),
    ],
  )
}
