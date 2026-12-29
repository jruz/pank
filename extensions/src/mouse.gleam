import pank/editor as e

pub fn bindings() -> e.Mouse {
  let chat = [e.Mode("chat"), e.Shift(False)]
  e.Mouse(1, [
    e.MouseRule(e.Release, True, False, chat, e.Copy),
    e.MouseRule(e.Release, False, False, [], e.CancelSelection),
    e.MouseRule(e.Press, True, True, chat, e.Jump),
    e.MouseRule(e.Press, True, False, chat, e.Start),
    e.MouseRule(e.Drag, True, False, chat, e.Extend),
  ])
}
