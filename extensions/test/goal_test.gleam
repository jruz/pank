import listeners/goal
import pank/document as d
import pank/listener as l

fn run(state, event) {
  goal.update(
    state,
    event,
    l.Text(fn(a, _) { [a] }, fn(_, _) { False }, fn(_) { 0 }),
  )
}

fn row(id, major, left) {
  d.Obj([
    d.Field("major", d.Num(major)),
    d.Field("id", d.Str(id)),
    d.Field("remaining", d.Num(left)),
    d.Field("checked", d.Num(1)),
  ])
}

fn plan(left, blocked) {
  d.Obj([
    d.Field("blocked", d.Flag(blocked)),
    d.Field(
      "phases",
      d.Arr([
        row("1", 1, left),
        row("2.1", 2, 0),
        row("2.2", 2, 1),
        row("3", 3, 1),
      ]),
    ),
  ])
}

fn initial() {
  goal.register().initial
}

fn finish(state) {
  let review = run(state, l.PlanFinished(d.Num(2), plan(1, False)))
  run(review.state, l.AgentSettled(l.User, l.Done))
}

pub fn set_records_only_the_target_test() {
  let args = d.Obj([d.Field("phase", d.Num(2))])
  let start = initial()
  let facts = plan(1, False)
  let request = l.PlanRequest("goal_set", args, d.Null, facts)
  let set = run(start, request)
  let expected = "Goal Phase 2, Phase 1 has 1 item remaining."
  assert set.effects
    == [
      l.Respond(
        expected,
        expected,
        "[{\"namespace\":\"goal.phase\",\"data\":2}]",
      ),
    ]
  let other =
    run(
      initial(),
      l.PlanRequest("goal_status", d.Obj([]), d.Null, plan(1, False)),
    )
  assert other.effects == [l.reply("No active goal.")]
}

pub fn restore_and_advance_to_parallel_sibling_test() {
  let first = finish(initial())
  let assert [l.SubmitWith(prompt, rows)] = first.effects
  assert prompt
    == "Goal of completing the plan till phase 2 is not met: Phase 1 has 1 item remaining."
  let more = run(initial(), l.PlanFinished(d.Num(2), plan(4, False)))
  let assert [l.SubmitWith(plural, other)] =
    run(more.state, l.AgentSettled(l.User, l.Done)).effects
  assert plural
    == "Goal of completing the plan till phase 2 is not met: Phase 1 has 4 items remaining."
  assert rows != other
  let next = run(first.state, l.PlanFinished(d.Num(2), plan(0, False)))
  let settled = run(next.state, l.AgentSettled(l.WorkerNotice, l.Done))
  let assert [
    l.SubmitWith(
      "Goal of completing the plan till phase 2 is not met: Phase 2.2 has 1 item remaining.",
      _,
    ),
  ] = settled.effects
  assert run(settled.state, l.AgentSettled(l.User, l.Done)).effects == []
}

pub fn complete_clears_and_ignores_later_phases_test() {
  let complete = run(initial(), l.PlanFinished(d.Num(1), plan(0, False)))
  let assert [l.Respond(_, _, entries)] = complete.effects
  assert entries == "[{\"namespace\":\"goal.phase\",\"data\":null}]"
  let assert [l.Display(_)] =
    run(complete.state, l.AgentSettled(l.User, l.Done)).effects
}

pub fn pause_and_clear_test() {
  let first = finish(initial())
  let second = finish(first.state)
  let assert [l.Display(_)] = finish(second.state).effects
  let blocked = run(initial(), l.PlanFinished(d.Num(2), plan(1, True)))
  let assert [l.Display(_)] =
    run(blocked.state, l.AgentSettled(l.User, l.Done)).effects
  let waiting = run(initial(), l.PlanFinished(d.Num(2), plan(1, False)))
  assert run(waiting.state, l.AgentSettled(l.User, l.Cancelled)).effects == []
  let cleared =
    run(waiting.state, l.PlanRequest("goal_clear", d.Obj([]), d.Num(2), d.Null))
  assert run(cleared.state, l.AgentSettled(l.User, l.Done)).effects == []
}
