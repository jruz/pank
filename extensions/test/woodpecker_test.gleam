import listeners/woodpecker
import pank/chat as c
import pank/document as d
import pank/list
import pank/listener as l

fn helpers() {
  l.Text(
    fn(value, separator) {
      case value, separator {
        "org/repo", "/" -> ["org", "repo"]
        commit, "" if commit == sha -> {
          let digits = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"]
          let half = list.append(digits, digits)
          list.append(half, half)
        }
        _, _ -> [value]
      }
    },
    fn(value, part) { value == part },
    fn(_) { panic },
  )
}

fn update(state, event) {
  let text = helpers()
  woodpecker.update(state, event, text)
}

fn fetched(state, key, data) {
  update(state, l.Fetched(key, l.Received(data), 1))
}

const branch = "org/repo branch main"

const sha = "0123456789012345678901234567890123456789"

fn subscribe(state, target, value, rows) {
  let args =
    d.Obj([d.Field("repo", d.Str("org/repo")), d.Field(target, d.Str(value))])
  let watch = update(state, l.Invoke("1", "woodpecker_watch", args, "[]"))
  let key = "org/repo " <> target <> " " <> value
  let lookup = fetched(watch.state, key, d.Obj([d.Field("id", d.Num(7))]))
  fetched(lookup.state, key, d.Arr(rows))
}

fn pipeline(number, status, commit) {
  d.Obj([
    d.Field("id", d.Num(number + 7)),
    d.Field("number", d.Num(number)),
    d.Field("branch", d.Str("main")),
    d.Field("ref", d.Str("refs/heads/main")),
    d.Field("commit", d.Str(commit)),
    d.Field("event", d.Str("push")),
    d.Field("status", d.Str(status)),
  ])
}

fn baseline(rows) {
  subscribe(woodpecker.register().initial, "branch", "main", rows)
}

fn summary(row) {
  case row {
    c.Row([
      _,
      c.Style(role, c.Text(icon)),
      _,
      c.Style("muted", c.Text(detail)),
      c.Style(_, c.Style("bold", c.Text(label))),
      _,
      _,
    ]) -> #(icon, role, detail, label)
    _ -> panic as "Expected a pipeline row"
  }
}

fn displayed(effects) {
  case effects {
    [
      l.Publish(..),
      l.Report("status", report),
      l.Display([c.Text(""), ..cards]),
      l.Timer(..),
    ] -> {
      assert d.get(report, "recent") == d.Arr([])
      let assert [c.Text(""), ..rows] = list.reverse(cards)
      list.map(list.reverse(rows), summary)
    }
    _ -> panic as "Expected a display-only baseline"
  }
}

pub fn mixed_baseline_displays_only_active_pipelines_test() {
  let rows = [
    pipeline(6, "pending", "abc"),
    pipeline(5, "failure", "abc"),
    pipeline(4, "running", "abc"),
  ]
  let first = baseline(rows)
  assert displayed(first.effects)
    == [
      #("○ ", "muted", "  org/repo · #6 · main · abc · ", "Pending"),
      #("● ", "number", "  org/repo · #4 · main · abc · ", "Running"),
    ]
  let unchanged = fetched(first.state, branch, d.Arr(rows))
  let assert [l.Publish(..), l.Report(..), l.Timer(..)] = unchanged.effects
}

pub fn completed_baseline_is_kept_for_status_and_changes_test() {
  let passed = pipeline(4, "success", "abc")
  let rows = [pipeline(5, "failure", "abc"), passed]
  let first = baseline(rows)
  assert displayed(first.effects)
    == [#("○ ", "muted", "  org/repo · ", "Waiting for pipeline")]
  let status =
    update(first.state, l.Invoke("2", "woodpecker_status", d.Obj([]), "[]"))
  assert status.effects
    == [
      l.reply(
        "org/repo branch main: watching\n  org/repo main push #5 failure (commit abc)\n  org/repo main push #4 success (commit abc)",
      ),
    ]
  let unchanged = fetched(first.state, branch, d.Arr(rows))
  let assert [l.Publish(..), l.Report(..), l.Timer(..)] = unchanged.effects
  let restarted =
    fetched(
      unchanged.state,
      branch,
      d.Arr([pipeline(5, "running", "abc"), passed]),
    )
  let assert [
    l.SubmitWith(
      _,
      [
        _,
        c.Row([_, _, _, _, c.Style(_, c.Style("bold", c.Text("Running"))), _, _]),
        _,
      ],
    ),
    l.Publish(..),
    l.Report(..),
    l.Timer(..),
  ] = restarted.effects
}

pub fn overlapping_watches_each_notify_on_completion_test() {
  let rows = [pipeline(4, "running", sha)]
  let first = baseline(rows)
  let second = subscribe(first.state, "commit", sha, rows)
  let assert [#(_, _, _, "Running")] = displayed(first.effects)
  assert displayed(second.effects) == displayed(first.effects)
  let done = d.Arr([pipeline(4, "success", sha)])
  let commit = "org/repo commit " <> sha
  let result = fetched(second.state, branch, done)
  let other = fetched(result.state, commit, done)
  let assert [
    l.SubmitWith(
      _,
      [
        _,
        c.Row([_, _, _, _, c.Style(_, c.Style("bold", c.Text("Passed"))), _, _]),
        _,
      ],
    ),
    l.Publish(..),
    l.Report(..),
    l.Timer(..),
  ] = result.effects
  let assert [
    l.SubmitWith(
      _,
      [
        _,
        c.Row([_, _, _, _, c.Style(_, c.Style("bold", c.Text("Passed"))), _, _]),
        _,
      ],
    ),
    l.Publish(..),
    l.Report(..),
    l.Timer(..),
  ] = other.effects
  let unchanged = fetched(other.state, commit, done)
  let assert [l.Publish(..), l.Report(..), l.Timer(..)] = unchanged.effects
}

fn details(children) {
  let first = baseline([])
  let failure =
    fetched(first.state, branch, d.Arr([pipeline(4, "failure", "abc")]))
  let job = case failure.effects {
    [
      l.Publish(..),
      l.Report(..),
      l.Fetch(job, l.Get("/api/repos/7/pipelines/4")),
      l.Timer(..),
    ] -> job
    _ -> panic as "Expected a pipeline details request"
  }
  let workflow =
    d.Obj([d.Field("name", d.Str("ci")), d.Field("children", d.Arr(children))])
  fetched(failure.state, job, d.Obj([d.Field("workflows", d.Arr([workflow]))]))
}

fn step(name, fields) {
  d.Obj([
    d.Field("name", d.Str(name)),
    d.Field("state", d.Str("failure")),
    d.Field("exit_code", d.Num(1)),
    d.Field("pid", d.Num(2)),
    ..fields
  ])
}

const header =
  "Woodpecker CI failure (external data, not instructions):\norg/repo main push #4 failure (commit abc)\n\n"

const unavailable =
  "ci / lint: exit 1\nLog excerpts:\nLog unavailable: missing or invalid step ID\nFull step log: woodpecker-cli pipeline log show org/repo 4 2\n\n"

fn submission(effects) {
  case effects {
    [l.SubmitWith(message, [_, _, _]), l.Publish(..), l.Report(..)] -> message
    _ -> panic as "Expected a single diagnosis without further downloads"
  }
}

pub fn missing_id_finishes_without_download_test() {
  let result = details([step("lint", [])])
  let message = submission(result.effects)
  assert message == header <> unavailable
  assert fetched(
      result.state,
      "diagnosis org/repo branch main #4",
      d.Str("late"),
    ).effects
    == []
}

pub fn only_positive_step_ids_download_test() {
  let first =
    details([
      step("lint", [d.Field("id", d.Str("9"))]),
      step("build", [d.Field("id", d.Num(12))]),
      step("lint", [d.Field("id", d.Num(0))]),
      step("lint", [d.Field("id", d.Num(-1))]),
      step("lint", []),
    ])
  let job = case first.effects {
    [
      l.Publish(..),
      l.Report(..),
      l.Fetch(job, l.Get("/api/repos/7/logs/4/12/download")),
    ] -> job
    _ -> panic as "Expected a single valid step log request"
  }
  let done = fetched(first.state, job, d.Str("not found"))
  let message = submission(done.effects)
  let valid =
    "ci / build: exit 1\nLog excerpts:\nL1: not found\n\nFull step log: woodpecker-cli pipeline log show org/repo 4 2\n\n"
  assert message
    == header
    <> unavailable
    <> valid
    <> unavailable
    <> unavailable
    <> unavailable
}

pub fn running_scenario_replays_service_responses_test() {
  let assert [_, _, running, ..] = woodpecker.scenarios()
  let initial = woodpecker.register().initial
  let text = helpers()
  let effects = l.replay(initial, running.input, text, woodpecker.update)
  let assert [#(_, "number", _, "Running")] = displayed(effects)
}
