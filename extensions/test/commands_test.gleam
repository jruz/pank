import commands
import pank/commands as c
import pank/document as d

fn environment(report: d.Json) -> c.Environment {
  let model =
    c.ModelInfo(
      "codex",
      "gpt",
      "high",
      c.Absent,
      c.Absent,
      c.Absent,
      c.Absent,
      c.Absent,
      c.Absent,
    )
  let peers = [c.Online("self", "idle", "/project")]
  c.Environment(
    "self",
    1000,
    model,
    report,
    c.Present(c.Mailbox("/mail", peers)),
  )
}

pub fn messenger_counts_and_rows_test() {
  let report =
    d.Obj([
      d.Field("unread", d.Num(0)),
      d.Field("received", d.Num(102)),
      d.Field("sent", d.Num(34)),
      d.Field("acknowledged", d.Num(5)),
      d.Field("recent", d.Arr([d.Str("latest"), d.Str("earlier")])),
    ])
  assert commands.execute("messenger", "", environment(report))
    == "Messenger: online in /mail
Mailbox: 0 unread, 102 received, 34 sent, 5 acknowledged
Sessions:
  self  idle  /project  (this session)
Recent:
  latest
  earlier"
}

pub fn woodpecker_elapsed_seconds_test() {
  let watch =
    d.Obj([
      d.Field("label", d.Str("main")),
      d.Field("state", d.Str("watching")),
      d.Field("checked", d.Num(875)),
      d.Field("pipelines", d.Arr([d.Str("#12 running")])),
    ])
  let event =
    d.Obj([d.Field("time", d.Num(1001)), d.Field("text", d.Str("started"))])
  let report =
    d.Obj([
      d.Field("watches", d.Arr([watch])),
      d.Field("recent", d.Arr([event])),
    ])
  assert commands.execute("woodpecker", "", environment(report))
    == "Woodpecker watches:
  main  watching  checked 125s ago
    #12 running
Recent:
  0s ago  started"
}

pub fn help_groups_and_shortcuts_test() {
  assert commands.execute("help", "", environment(d.Null))
    == "Codex accounts: /account [name]
Commands: /api-keys  /config  /fast  /help  /palette (Ctrl+Space)  /preview pending | running | failure | monitoring-error
Context: /cache  /compact  /context  /omit N  /restore N  /usage
Sessions: /clear  /clw  /continue  /new  /reference id  /reference-this  /resume [id[@entry]]  /sessions
DeepSeek: /deepseek status | balance | models | endpoint [URL | reset]
Instructions: /instructions  /reload
Jobs: /job N  /jobs  /log N/M  /stop-job N
Messages between sessions: /messenger
Delegation: /subagents
Tools: /toggle-tools (Alt+O)  /tools 0|1|2 (Ctrl+1)
CI watches: /woodpecker
Codex models: /codex-models
Shortcuts: ? on an empty draft or in tool views
Scroll: mouse wheel or PgUp/PgDn  Ctrl+Home oldest  Ctrl+End latest  Alt+PgUp/PgDn messages
Mouse: Drag selects and copies. Wheel scrolls. Shift+drag selects natively. Alt+M toggles capture.
Model: Ctrl+P next preset  Shift+Tab next supported thinking level
Logs: run pank logs in a shell for their location and detail levels
Edit: Ctrl+A/E line start/end  Alt+B/F word left/right  Ctrl+W and Alt+D delete a word  Ctrl+U/K delete to line start/end  Ctrl+Y paste
Enter sends or steers. Shift+Enter or Ctrl+J adds a line. Esc cancels. Esc twice stops background jobs. Press twice while idle to exit."
}

pub fn subagent_report_separates_rows_test() {
  let reviewer =
    c.Subagent(
      "a",
      "Reviewer",
      "Review changes",
      "ready",
      c.Present(True),
      c.Present("session-a"),
      c.Present("/project"),
    )
  let worker =
    c.Subagent(
      "b",
      "Worker",
      "Run tests",
      "running",
      c.Absent,
      c.Absent,
      c.Absent,
    )
  assert commands.subagent_report([reviewer, worker]) == "Subagents:
Reviewer  ·  report current
  session-a
  /project
  Review changes
Worker  ·  running
  b
  Run tests"
}
