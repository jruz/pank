import pank/commands as c
import pank/editor as e

pub fn registry() -> List(c.Command) {
  [
    c.Command(
      id: "account",
      name: "/account",
      title: "Codex accounts · Switch",
      shortcut: "",
      help: "Switch to the next saved account. Use /account NAME to choose one.",
      group: "Codex accounts",
      usage: "[name]",
      arguments: c.OptionalArgs,
      target: c.Extension,
    ),
    c.Command(
      id: "api-keys",
      name: "/api-keys",
      title: "API keys",
      shortcut: "",
      help: "Add, replace or delete a saved API key.",
      group: "Commands",
      usage: "",
      arguments: c.NoArgs,
      target: c.ApiKeys,
    ),
    c.Command(
      id: "cache",
      name: "/cache",
      title: "Cache",
      shortcut: "",
      help: "Inspect prompt cache usage.",
      group: "Context",
      usage: "",
      arguments: c.NoArgs,
      target: c.Cache,
    ),
    c.Command(
      id: "clear",
      name: "/clear",
      title: "Clear session",
      shortcut: "",
      help: "Start a new session.",
      group: "Sessions",
      usage: "",
      arguments: c.NoArgs,
      target: c.Alias("new"),
    ),
    c.Command(
      id: "clw",
      name: "/clw",
      title: "Clear session",
      shortcut: "",
      help: "Start a new session.",
      group: "Sessions",
      usage: "",
      arguments: c.NoArgs,
      target: c.Alias("new"),
    ),
    c.Command(
      id: "codex-models",
      name: "/codex-models",
      title: "Refresh Codex models",
      shortcut: "",
      help: "Refresh the model catalog from GitHub and OpenAI.",
      group: "Codex models",
      usage: "",
      arguments: c.NoArgs,
      target: c.Extension,
    ),
    c.Command(
      id: "compact",
      name: "/compact",
      title: "Compact context",
      shortcut: "",
      help: "Continue in this session with message text and current runtime state, without tool history.",
      group: "Context",
      usage: "",
      arguments: c.NoArgs,
      target: c.Workflow,
    ),
    c.Command(
      id: "config",
      name: "/config",
      title: "Configuration",
      shortcut: "",
      help: "Show the active provider, model, thinking level and context window.",
      group: "Commands",
      usage: "",
      arguments: c.NoArgs,
      target: c.Notice,
    ),
    c.Command(
      id: "context",
      name: "/context",
      title: "Manage context",
      shortcut: "",
      help: "Choose which turns to include in working context.",
      group: "Context",
      usage: "",
      arguments: c.NoArgs,
      target: c.Context,
    ),
    c.Command(
      id: "continue",
      name: "/continue",
      title: "Continue session",
      shortcut: "",
      help: "Resume the latest session in this project.",
      group: "Sessions",
      usage: "",
      arguments: c.NoArgs,
      target: c.Continue,
    ),
    c.Command(
      id: "deepseek",
      name: "/deepseek",
      title: "DeepSeek account",
      shortcut: "",
      help: "Use status, balance, models or endpoint [trusted base URL | reset].",
      group: "DeepSeek",
      usage: "status | balance | models | endpoint [URL | reset]",
      arguments: c.OptionalArgs,
      target: c.Extension,
    ),
    c.Command(
      id: "fast",
      name: "/fast",
      title: "Toggle Fast",
      shortcut: "",
      help: "Toggle Fast for the current main preset.",
      group: "Commands",
      usage: "",
      arguments: c.NoArgs,
      target: c.Model("fast"),
    ),
    c.Command(
      id: "handoff",
      name: "/handoff",
      title: "Hand off session",
      shortcut: "",
      help: "Continue from the saved conversation with fresh context.",
      group: "Sessions",
      usage: "",
      arguments: c.NoArgs,
      target: c.Workflow,
    ),
    c.Command(
      id: "help",
      name: "/help",
      title: "Command help",
      shortcut: "",
      help: "List slash commands and keyboard shortcuts.",
      group: "Commands",
      usage: "",
      arguments: c.NoArgs,
      target: c.Help,
    ),
    c.Command(
      id: "instructions",
      name: "/instructions",
      title: "Instructions",
      shortcut: "",
      help: "Show loaded instructions.",
      group: "Instructions",
      usage: "",
      arguments: c.NoArgs,
      target: c.Instructions,
    ),
    c.Command(
      id: "job",
      name: "/job",
      title: "Inspect job",
      shortcut: "",
      help: "Use /job N to inspect a background job.",
      group: "Jobs",
      usage: "N",
      arguments: c.OptionalArgs,
      target: c.Job,
    ),
    c.Command(
      id: "jobs",
      name: "/jobs",
      title: "Background jobs",
      shortcut: "",
      help: "List background jobs.",
      group: "Jobs",
      usage: "",
      arguments: c.NoArgs,
      target: c.Jobs,
    ),
    c.Command(
      id: "log",
      name: "/log",
      title: "Live output",
      shortcut: "",
      help: "Use /log N/M to follow command M of job N.",
      group: "Jobs",
      usage: "N/M",
      arguments: c.OptionalArgs,
      target: c.Log,
    ),
    c.Command(
      id: "messenger",
      name: "/messenger",
      title: "Messenger",
      shortcut: "",
      help: "Inspect the mailbox and connected sessions.",
      group: "Messages between sessions",
      usage: "",
      arguments: c.NoArgs,
      target: c.PeerNotice,
    ),
    c.Command(
      id: "new",
      name: "/new",
      title: "New session",
      shortcut: "",
      help: "Start a fresh conversation.",
      group: "Sessions",
      usage: "",
      arguments: c.NoArgs,
      target: c.New,
    ),
    c.Command(
      id: "omit",
      name: "/omit",
      title: "Omit turn",
      shortcut: "",
      help: "Use /omit N to remove a turn from working context.",
      group: "Context",
      usage: "N",
      arguments: c.OptionalArgs,
      target: c.Omit,
    ),
    c.Command(
      id: "palette",
      name: "/palette",
      title: "Command palette",
      shortcut: "Ctrl+Space",
      help: "Search actions and shortcuts.",
      group: "Commands",
      usage: "",
      arguments: c.NoArgs,
      target: c.Palette,
    ),
    c.Command(
      id: "preview",
      name: "/preview",
      title: "Pipeline preview",
      shortcut: "",
      help: "Use /preview running to show a sample CI pipeline.",
      group: "Commands",
      usage: "pending | running | failure | monitoring-error",
      arguments: c.OptionalArgs,
      target: c.Preview,
    ),
    c.Command(
      id: "reference",
      name: "/reference",
      title: "Reference session",
      shortcut: "",
      help: "Choose a session to reference.",
      group: "Sessions",
      usage: "[id]",
      arguments: c.OptionalArgs,
      target: c.Reference,
    ),
    c.Command(
      id: "reference-this",
      name: "/reference-this",
      title: "Reference current session",
      shortcut: "",
      help: "Reference this session by ID.",
      group: "Sessions",
      usage: "",
      arguments: c.NoArgs,
      target: c.ReferenceCurrent,
    ),
    c.Command(
      id: "reload",
      name: "/reload",
      title: "Reload instructions",
      shortcut: "",
      help: "Reload instructions and skills.",
      group: "Instructions",
      usage: "",
      arguments: c.NoArgs,
      target: c.Reload,
    ),
    c.Command(
      id: "restore",
      name: "/restore",
      title: "Restore turn",
      shortcut: "",
      help: "Use /restore N to include a turn again.",
      group: "Context",
      usage: "N",
      arguments: c.OptionalArgs,
      target: c.Restore,
    ),
    c.Command(
      id: "resume",
      name: "/resume",
      title: "Resume session",
      shortcut: "",
      help: "Choose a saved session to resume.",
      group: "Sessions",
      usage: "[id[@entry]]",
      arguments: c.OptionalArgs,
      target: c.Resume,
    ),
    c.Command(
      id: "sessions",
      name: "/sessions",
      title: "Saved sessions",
      shortcut: "",
      help: "Browse project sessions.",
      group: "Sessions",
      usage: "",
      arguments: c.NoArgs,
      target: c.Sessions,
    ),
    c.Command(
      id: "stop-job",
      name: "/stop-job",
      title: "Stop job",
      shortcut: "",
      help: "Use /stop-job N to stop a background job.",
      group: "Jobs",
      usage: "N",
      arguments: c.OptionalArgs,
      target: c.StopJob,
    ),
    c.Command(
      id: "subagents",
      name: "/subagents",
      title: "Subagent roster",
      shortcut: "",
      help: "Show assignments, states, session IDs and working directories.",
      group: "Delegation",
      usage: "",
      arguments: c.NoArgs,
      target: c.Subagents,
    ),
    c.Command(
      id: "toggle-tools",
      name: "/toggle-tools",
      title: "Toggle tools",
      shortcut: "Alt+O",
      help: "Show main tools.",
      group: "Tools",
      usage: "",
      arguments: c.NoArgs,
      target: c.Editor(e.Compact),
    ),
    c.Command(
      id: "tools",
      name: "/tools",
      title: "Main tools",
      shortcut: "Ctrl+1",
      help: "Inspect main tool calls.",
      group: "Tools",
      usage: "0|1|2",
      arguments: c.NoArgs,
      target: c.Editor(e.Compact),
    ),
    c.Command(
      id: "usage",
      name: "/usage",
      title: "Usage",
      shortcut: "",
      help: "Show session usage.",
      group: "Context",
      usage: "",
      arguments: c.NoArgs,
      target: c.Usage,
    ),
    c.Command(
      id: "woodpecker",
      name: "/woodpecker",
      title: "Woodpecker",
      shortcut: "",
      help: "Inspect CI watches and recent events.",
      group: "CI watches",
      usage: "",
      arguments: c.NoArgs,
      target: c.Notice,
    ),
  ]
}

pub fn transform(draft: String) -> c.InputDecision {
  c.Send(draft)
}

fn optional_text(value: c.Optional(String), fallback: String) -> String {
  case value {
    c.Present(text) -> text
    c.Absent -> fallback
  }
}

fn setting_text(value: c.Optional(c.Setting)) -> String {
  case value {
    c.Present(c.Setting(setting, source)) -> setting <> " (" <> source <> ")"
    c.Absent -> "unspecified"
  }
}

fn config_report(model: c.ModelInfo) -> String {
  "Configuration"
  <> "\nProvider: "
  <> model.provider
  <> "\nModel: "
  <> model.name
  <> "\nReasoning effort: "
  <> model.effort
  <> " ("
  <> optional_text(model.effort_source, "override")
  <> ")"
  <> "\nReasoning summary: "
  <> setting_text(model.reasoning_summary)
  <> "\nVerbosity: "
  <> setting_text(model.verbosity)
  <> "\nService tier: "
  <> setting_text(model.service_tier)
  <> "\nContext window: "
  <> optional_text(model.context, "unspecified")
  <> "\nMaximum context: "
  <> optional_text(model.maximum, "unspecified")
}

fn has_self(peers: List(c.Peer), session: String) -> Bool {
  case peers {
    [] -> False
    [peer, ..rest] -> peer.id == session || has_self(rest, session)
  }
}

fn peer_rows(peers: List(c.Peer), session: String) -> String {
  case peers {
    [] -> ""
    [peer, ..rest] -> {
      let detail = case peer {
        c.Unreachable(_, failure) -> "unreachable: " <> failure
        c.Online(_, status, path) -> status <> "  " <> path
      }
      let marker = case peer.id == session {
        True -> "  (this session)"
        False -> ""
      }
      "\n  " <> peer.id <> "  " <> detail <> marker <> peer_rows(rest, session)
    }
  }
}

fn indent_rows(rows: List(String), prefix: String) -> String {
  case rows {
    [] -> ""
    [row, ..rest] -> prefix <> row <> indent_rows(rest, prefix)
  }
}

fn messenger_report(status: c.Optional(c.Messenger)) -> String {
  case status {
    c.Absent -> "Messenger has not started."
    c.Present(data) -> {
      let state = case has_self(data.peers, data.session) {
        True -> "online"
        False -> "offline"
      }
      let sessions = case data.peers {
        [] -> " none"
        _ -> peer_rows(data.peers, data.session)
      }
      let recent = case data.recent {
        [] -> " none"
        rows -> indent_rows(rows, "\n  ")
      }
      "Messenger: "
      <> state
      <> " in "
      <> data.directory
      <> "\nMailbox: "
      <> data.unread
      <> " unread, "
      <> data.received
      <> " received, "
      <> data.sent
      <> " sent, "
      <> data.acknowledged
      <> " acknowledged"
      <> "\nSessions:"
      <> sessions
      <> "\nRecent:"
      <> recent
    }
  }
}

fn elapsed(now: Int, time: Int) -> String {
  let seconds = case now - time {
    delta if delta > 0 -> delta
    _ -> 0
  }
  c.number(seconds) <> "s ago"
}

fn watch_rows(watches: List(c.Watch), now: Int) -> String {
  case watches {
    [] -> ""
    [watch, ..rest] -> {
      let checked = case watch.checked {
        c.Present(time) -> "  checked " <> elapsed(now, time)
        c.Absent -> ""
      }
      "\n  "
      <> watch.label
      <> "  "
      <> watch.state
      <> checked
      <> indent_rows(watch.pipelines, "\n    ")
      <> watch_rows(rest, now)
    }
  }
}

fn recent_events(events: List(c.RecentEvent), now: Int) -> String {
  case events {
    [] -> ""
    [event, ..rest] ->
      "\n  "
      <> elapsed(now, event.time)
      <> "  "
      <> event.text
      <> recent_events(rest, now)
  }
}

fn woodpecker_report(status: c.Optional(c.Woodpecker), now: Int) -> String {
  case status {
    c.Absent -> "Woodpecker watches: none\nRecent: none"
    c.Present(data) -> {
      let watches = case data.watches {
        [] -> " none"
        items -> watch_rows(items, now)
      }
      let recent = case data.recent {
        [] -> " none"
        items -> recent_events(items, now)
      }
      "Woodpecker watches:" <> watches <> "\nRecent:" <> recent
    }
  }
}

fn has_group(groups: List(String), target: String) -> Bool {
  case groups {
    [] -> False
    [group, ..rest] -> group == target || has_group(rest, target)
  }
}

fn collect_groups(items: List(c.Command), seen: List(String)) -> List(String) {
  case items {
    [] -> []
    [item, ..rest] ->
      case has_group(seen, item.group) {
        True -> collect_groups(rest, seen)
        False -> [item.group, ..collect_groups(rest, [item.group, ..seen])]
      }
  }
}

fn command_label(item: c.Command) -> String {
  let base = case item.usage {
    "" -> item.name
    usage -> item.name <> " " <> usage
  }
  case item.shortcut {
    "" -> base
    shortcut -> base <> " (" <> shortcut <> ")"
  }
}

fn group_entries(items: List(c.Command), group: String) -> List(String) {
  case items {
    [] -> []
    [item, ..rest] ->
      case item.group == group {
        True -> [command_label(item), ..group_entries(rest, group)]
        False -> group_entries(rest, group)
      }
  }
}

fn group_lines(items: List(c.Command), groups: List(String)) -> List(String) {
  case groups {
    [] -> []
    [group, ..rest] -> {
      let entries = group_entries(items, group)
      let line = group <> ": " <> c.join(entries, "  ")
      [line, ..group_lines(items, rest)]
    }
  }
}

fn help_report() -> String {
  let items = registry()
  let groups = collect_groups(items, [])
  let command_lines = group_lines(items, groups)
  let footer = [
    "Shortcuts: ? on an empty draft or in tool views",
    "Scroll: mouse wheel or PgUp/PgDn  Ctrl+Home oldest  Ctrl+End latest  Alt+PgUp/PgDn messages",
    "Mouse: Drag selects and copies. Wheel scrolls. Shift+drag selects natively. Alt+M toggles capture.",
    "Model: Ctrl+P next preset  Shift+Tab next supported thinking level",
    "Logs: run pank logs in a shell for their location and detail levels",
    "Edit: Ctrl+A/E line start/end  Alt+B/F word left/right  Ctrl+W and Alt+D delete a word  Ctrl+U/K delete to line start/end  Ctrl+Y paste",
    "Enter sends or steers. Shift+Enter or Ctrl+J adds a line. Esc cancels. Esc twice stops background jobs. Press twice while idle to exit.",
  ]
  c.join(command_lines, "\n") <> "\n" <> c.join(footer, "\n")
}

pub fn execute(id: String, _args: String, ctx: c.Environment) -> String {
  case id {
    "help" -> help_report()
    "config" -> config_report(ctx.model)
    "messenger" -> messenger_report(ctx.messenger)
    "woodpecker" -> woodpecker_report(ctx.woodpecker, ctx.now)
    _ -> "Unhandled command: " <> id
  }
}

fn subagent_row(agent: c.Subagent) -> String {
  let identity = optional_text(agent.session, agent.id)
  let directory = case agent.cwd {
    c.Present(cwd) -> "\n  " <> cwd
    c.Absent -> ""
  }
  agent.role
  <> "  ·  "
  <> agent.message
  <> "  ·  "
  <> agent.state
  <> "\n  "
  <> identity
  <> directory
}

fn subagent_rows(agents: List(c.Subagent)) -> List(String) {
  case agents {
    [] -> []
    [agent, ..rest] -> [subagent_row(agent), ..subagent_rows(rest)]
  }
}

pub fn subagent_report(agents: List(c.Subagent)) -> String {
  case agents {
    [] -> "No subagents."
    items -> {
      let rows = subagent_rows(items)
      "Subagents:\n" <> c.join(rows, "\n")
    }
  }
}
