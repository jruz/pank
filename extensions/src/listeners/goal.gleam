import pank/chat as c
import pank/document as d
import pank/listener as l

pub type State {
  State(progress: String, repeats: Int, pending: List(l.Effect))
}

const idle = State("", 0, [])

const empty =
  "{\"type\":\"object\",\"properties\":{},\"additionalProperties\":false}"

pub fn register() {
  l.Registered(idle, [
    l.PlanReview("goal.phase"),
    l.Settlement,
    l.Turns,
    l.Tool(
      "goal_set",
      "Set the orchestrator's session goal through this PLAN.md phase, including all earlier phases. Use only for requested work. Re-set to resume a stalled goal.",
      "{\"type\":\"object\",\"properties\":{\"phase\":{\"type\":\"integer\",\"minimum\":1}},\"required\":[\"phase\"],\"additionalProperties\":false}",
    ),
    l.Tool(
      "goal_status",
      "Check the session goal and the earliest unfinished phase.",
      empty,
    ),
    l.Tool(
      "goal_clear",
      "Stop automatic goal reminders in this session.",
      empty,
    ),
  ])
}

type Progress {
  Invalid
  Complete
  Open(String, Int, Int)
}

fn scan(rows, target, found, result) {
  case rows {
    [] ->
      case found {
        True -> result
        False -> Invalid
      }
    [row, ..rest] ->
      case d.get(row, "major"), d.get(row, "remaining"), d.get(row, "checked") {
        d.Num(major), d.Num(left), d.Num(done) if major <= target -> {
          let next = case result, left, done {
            _, 0, 0 -> Invalid
            Complete, n, _ if n > 0 -> Open(d.field(row, "id"), n, done)
            _, _, _ -> result
          }
          scan(rest, target, major == target, next)
        }
        d.Num(_), _, _ -> scan([], target, found, result)
        _, _, _ -> Invalid
      }
  }
}

fn record(message, value) {
  l.Respond(
    message,
    message,
    "[{\"namespace\":\"goal.phase\",\"data\":" <> value <> "}]",
  )
}

fn notice(message) {
  [
    c.Text(""),
    c.Row([
      c.Text(" "),
      c.Target("activity.agent", c.Text("← ")),
      c.Fit("…", c.Style("muted", c.Text(message))),
      c.Text(" "),
    ]),
    c.Text(""),
  ]
}

fn remaining(id, left) {
  let items = case left {
    1 -> " item"
    _ -> " items"
  }
  "Phase " <> id <> " has " <> d.decimal(left) <> items <> " remaining."
}

fn pause(state, message, automatic) {
  let pending = case automatic {
    True -> [l.Display(notice(message))]
    False -> []
  }
  l.Updated(State(..state, pending: pending), [l.reply(message)])
}

fn review(state, mode, target, plan) {
  let automatic = mode == "finish"
  let number = d.decimal(target)
  let title = "Goal Phase " <> number
  let phases = d.array(plan, "phases")
  case scan(phases, target, False, Complete) {
    Invalid if mode == "goal_set" ->
      l.Updated(state, [
        l.Reject(
          "Expected a readable PLAN.md with checkboxes in every phase through "
          <> number
          <> ".",
        ),
      ])
    Invalid ->
      pause(
        state,
        title <> " paused, check PLAN.md and the target phase.",
        automatic,
      )
    Complete -> {
      let message = title <> " completed."
      let pending = case automatic {
        True -> [l.Display(notice(message))]
        False -> []
      }
      l.Updated(State(..idle, pending: pending), [record(message, "null")])
    }
    Open(id, left, done) -> {
      let detail = remaining(id, left)
      let status = title <> ", " <> detail
      let stalled = title <> " paused, no progress detected."
      let progress = status <> d.decimal(done)
      let repeats = case state.progress == progress {
        True -> state.repeats + 1
        False -> 0
      }
      let blocked = d.get(plan, "blocked") == d.Flag(True)
      let message = case blocked {
        True -> title <> " paused, blocker in PLAN.md."
        False -> status
      }
      case mode {
        "goal_set" -> l.Updated(idle, [record(message, number)])
        _ if blocked -> pause(state, message, automatic)
        "goal_status" if state.repeats >= 2 && state.progress == progress ->
          pause(state, stalled, False)
        "goal_status" -> l.Updated(state, [l.reply(message)])
        _ if repeats >= 2 -> pause(State(progress, repeats, []), stalled, True)
        _ -> {
          let prompt =
            "Goal of completing the plan till phase "
            <> number
            <> " is not met: "
            <> detail
          l.Updated(
            State(progress, repeats, [l.SubmitWith(prompt, notice(status))]),
            [
              l.reply(message),
            ],
          )
        }
      }
    }
  }
}

pub fn update(state: State, event: l.Event, _: l.Text) {
  case event {
    l.PlanRequest("goal_clear", d.Obj([]), _, _) ->
      l.Updated(idle, [record("Goal cleared.", "null")])
    l.PlanRequest("goal_set", d.Obj([d.Field("phase", d.Num(n))]), _, plan)
      if n > 0
    -> review(state, "goal_set", n, plan)
    l.PlanRequest("goal_status", d.Obj([]), d.Num(n), plan) ->
      review(state, "goal_status", n, plan)
    l.PlanRequest("goal_status", d.Obj([]), _, _) ->
      l.Updated(idle, [l.reply("No active goal.")])
    l.PlanRequest(_, _, _, _) ->
      l.Updated(state, [
        l.Reject(
          "goal_set takes one positive integer phase. goal_clear and goal_status take no arguments.",
        ),
      ])
    l.PlanFinished(d.Num(n), plan) -> review(state, "finish", n, plan)
    l.AgentSettled(_, l.Done) ->
      l.Updated(State(..state, pending: []), state.pending)
    l.AgentSettled(_, _) | l.TurnStarted(_) ->
      l.Updated(State(..state, pending: []), [])
    _ -> l.Updated(state, [])
  }
}

pub fn scenarios() {
  let phase =
    d.Obj([
      d.Field("major", d.Num(1)),
      d.Field("id", d.Str("1")),
      d.Field("remaining", d.Num(4)),
      d.Field("checked", d.Num(2)),
    ])
  let plan =
    d.Obj([d.Field("phases", d.Arr([phase])), d.Field("blocked", d.Flag(False))])
  [
    l.scenario_after(
      "reminder",
      [l.PlanFinished(d.Num(1), plan)],
      l.AgentSettled(l.User, l.Done),
      [],
    ),
    l.scenario(
      "inactive",
      l.PlanRequest("goal_status", d.Obj([]), d.Null, d.Null),
      [],
    ),
  ]
}
