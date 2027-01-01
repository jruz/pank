import pank/editor as e

pub fn bindings() -> e.Mouse {
  let selectable = [e.Shift(False)]
  e.Mouse(1, [
    e.MouseRule(e.Release, True, False, selectable, e.Copy),
    e.MouseRule(e.Release, False, False, [], e.CancelSelection),
    e.MouseRule(e.Press, True, True, [e.Mode("chat"), ..selectable], e.Jump),
    e.MouseRule(e.Press, True, False, selectable, e.Start),
    e.MouseRule(e.Drag, True, False, selectable, e.Extend),
  ])
}
