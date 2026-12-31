import pank/chat as c
import pank/scenario
import pank/status as s

pub fn activityline(frame: Int, width: Int) {
  let call =
    c.LiveCall(
      s.Absent,
      "bash",
      c.BashCommand(c.SingleLine("gleam test"), s.Absent),
      c.CallRunning(1300),
      [],
    )
  [
    scenario.Scenario(
      "running",
      c.ActivitySnapshot(
        c.Streaming(False, s.Present(frame)),
        [],
        [],
        s.Present(call),
        width,
      ),
    ),
    scenario.Scenario(
      "retry",
      c.ActivitySnapshot(
        c.Idle,
        [],
        [c.Retry(s.Absent, 2, 4, 10, s.Present(503), "Unavailable")],
        s.Absent,
        width,
      ),
    ),
  ]
}

pub fn activity_frame(request: #(String, Int, Int)) {
  let #(name, frame, width) = request
  let samples = activityline(frame, width)
  find_activity(samples, name)
}

fn find_activity(samples, name) {
  case samples {
    [] -> panic as "Unknown activity scenario"
    [scenario.Scenario(key, data), ..] if key == name -> data
    [_, ..rest] -> find_activity(rest, name)
  }
}

pub fn messages() {
  [
    scenario.Scenario(
      "feedback",
      c.MessagesSnapshot(
        ["Session restored"],
        ["Select context turns"],
        ["Copied"],
        ["Unable to save"],
        s.Absent,
      ),
    ),
  ]
}

pub fn conversation() {
  let question = "What changed?"
  let answer = "The checks passed."
  let turn =
    c.ConversationSnapshot([
      c.UserMessage(0, [c.Paragraph([c.Plain(question)])]),
      c.AssistantMessage(
        1,
        80,
        [c.Paragraph([c.Bold([c.Plain(answer)])])],
        s.Present(5),
      ),
    ])
  [scenario.Scenario("turn", #([question, answer], turn))]
}

pub fn tools() {
  let call =
    c.CallCard(
      "bash",
      c.BashCommand(c.SingleLine("gleam test"), s.Absent),
      c.Live(c.CallSucceeded(1200, c.SingleLine("Tests passed")), []),
    )
  let worker =
    c.WorkerCard(
      "1",
      s.Absent,
      s.Present("/project"),
      "reviewer",
      "model",
      c.WorkerRunning,
      "Review changes",
      "Reading files",
      s.Present(500),
      3000,
      s.Absent,
    )
  [
    scenario.Scenario("calls", c.ToolsSnapshot(c.MainTools, True, 80, [call])),
    scenario.Scenario(
      "workers",
      c.ToolsSnapshot(c.SubagentTools, True, 80, [c.WorkerItem(worker)]),
    ),
  ]
}
