import activityline
import pank/chat as c
import pank/config
import pank/document as d
import pank/provider as p
import pank/status as s
import providers/codex

pub fn quota_wait_uses_the_provider_reset_test() {
  assert config.defaults().resume_after_limit
  let error =
    d.Obj([
      d.Field("type", d.Str("usage_limit_reached")),
      d.Field("resets_in_seconds", d.Num(90)),
    ])
  let body = d.Obj([d.Field("error", error)])
  let assert p.Limited(_, d.Num(1090)) =
    codex.handle(p.Rejection("429", body, 1000))
}

pub fn only_the_main_quota_wait_offers_turn_controls_test() {
  let time = c.Moment("2026-12-30", "30", "December", "12:30", "Wednesday")
  let main = c.Pause(s.Absent, "Codex", time, time)
  let worker = c.Pause(..main, agent: s.Present("builder"))
  let data =
    c.ActivitySnapshot(
      c.Streaming(False, s.Absent),
      [main, worker],
      [],
      s.Absent,
      60,
    )
  let assert [_, controls, _] = activityline.render(data).rows
  let text = c.Text("Esc cancel · Ctrl+P switch · Send to retry")
  assert controls == c.Row([c.Empty, c.Target("activity.retry", text)])
}
