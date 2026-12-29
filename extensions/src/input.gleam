import pank/editor as e
import pank/input as i

fn commands() {
  [
    i.Item(
      "/account",
      "Codex accounts · Switch",
      "",
      "Switch to the next saved account. Use /account NAME to choose one.",
      e.Command("/account"),
    ),
    i.Item(
      "/cache",
      "Cache",
      "",
      "Inspect prompt cache usage.",
      e.Command("/cache"),
    ),
    i.Item(
      "/clear",
      "Clear session",
      "",
      "Start a new session.",
      e.Command("/clear"),
    ),
    i.Item(
      "/clw",
      "Clear session",
      "",
      "Start a new session.",
      e.Command("/clw"),
    ),
    i.Item(
      "/codex-models",
      "Refresh Codex models",
      "",
      "Refresh the model catalog from GitHub and OpenAI.",
      e.Command("/codex-models"),
    ),
    i.Item(
      "/api-keys",
      "API keys",
      "",
      "Add, replace or delete a saved API key.",
      e.Command("/api-keys"),
    ),
    i.Item(
      "/compact",
      "Compact context",
      "",
      "Continue in this session with message text and current runtime state, without tool history.",
      e.Command("/compact"),
    ),
    i.Item(
      "/config",
      "Configuration",
      "",
      "Show the active provider, model, thinking level and context window.",
      e.Command("/config"),
    ),
    i.Item(
      "/context",
      "Manage context",
      "",
      "Choose which turns to include in working context.",
      e.Command("/context"),
    ),
    i.Item(
      "/continue",
      "Continue session",
      "",
      "Resume the latest session in this project.",
      e.Command("/continue"),
    ),
    i.Item(
      "/deepseek",
      "DeepSeek account",
      "",
      "Use status, balance, models or endpoint [trusted base URL | reset].",
      e.Command("/deepseek"),
    ),
    i.Item(
      "/fast",
      "Toggle Fast",
      "",
      "Toggle Fast for the current main preset.",
      e.Model("fast"),
    ),
    i.Item(
      "/handoff",
      "Hand off session",
      "",
      "Summarize the conversation for a fresh session.",
      e.Command("/handoff"),
    ),
    i.Item(
      "/help",
      "Command help",
      "",
      "List slash commands and keyboard shortcuts.",
      e.Command("/help"),
    ),
    i.Item(
      "/instructions",
      "Instructions",
      "",
      "Show loaded instructions.",
      e.Command("/instructions"),
    ),
    i.Item(
      "/job",
      "Inspect job",
      "",
      "Use /job N to inspect a background job.",
      e.Command("/job"),
    ),
    i.Item(
      "/log",
      "Live output",
      "",
      "Use /log N/M to follow command M of job N.",
      e.Command("/log"),
    ),
    i.Item(
      "/jobs",
      "Background jobs",
      "",
      "List background jobs.",
      e.Command("/jobs"),
    ),
    i.Item(
      "/messenger",
      "Messenger",
      "",
      "Inspect the mailbox and connected sessions.",
      e.Command("/messenger"),
    ),
    i.Item(
      "/new",
      "New session",
      "",
      "Start a fresh conversation.",
      e.Command("/new"),
    ),
    i.Item(
      "/omit",
      "Omit turn",
      "",
      "Use /omit N to remove a turn from working context.",
      e.Command("/omit"),
    ),
    i.Item(
      "/palette",
      "Command palette",
      "Ctrl+Space",
      "Search actions and shortcuts.",
      e.Palette,
    ),
    i.Item(
      "/preview",
      "Pipeline preview",
      "",
      "Use /preview running to show a sample CI pipeline.",
      e.Command("/preview"),
    ),
    i.Item(
      "/reference",
      "Reference session",
      "",
      "Choose a session to reference.",
      e.Command("/reference"),
    ),
    i.Item(
      "/reference-this",
      "Reference current session",
      "",
      "Reference this session by ID.",
      e.Command("/reference-this"),
    ),
    i.Item(
      "/reload",
      "Reload instructions",
      "",
      "Reload instructions and skills.",
      e.Command("/reload"),
    ),
    i.Item(
      "/restore",
      "Restore turn",
      "",
      "Use /restore N to include a turn again.",
      e.Command("/restore"),
    ),
    i.Item(
      "/resume",
      "Resume session",
      "",
      "Choose a saved session to resume.",
      e.Command("/resume"),
    ),
    i.Item(
      "/sessions",
      "Saved sessions",
      "",
      "Browse project sessions.",
      e.Command("/sessions"),
    ),
    i.Item(
      "/stop-job",
      "Stop job",
      "",
      "Use /stop-job N to stop a background job.",
      e.Command("/stop-job"),
    ),
    i.Item(
      "/subagents",
      "Subagent roster",
      "",
      "Show assignments, states, session IDs and working directories.",
      e.Command("/subagents"),
    ),
    i.Item(
      "/toggle-tools",
      "Toggle tools",
      "Alt+O",
      "Show main tools.",
      e.Edit(e.Compact),
    ),
    i.Item(
      "/tools",
      "Main tools",
      "Ctrl+1",
      "Inspect main tool calls.",
      e.Edit(e.Compact),
    ),
    i.Item("/usage", "Usage", "", "Show session usage.", e.Command("/usage")),
    i.Item(
      "/woodpecker",
      "Woodpecker",
      "",
      "Inspect CI watches and recent events.",
      e.Command("/woodpecker"),
    ),
  ]
}

fn presets(items: List(i.Preset), index: Int) -> List(i.Item) {
  case items {
    [] -> []
    [preset, ..rest] -> {
      let suffix = case preset.default_effort {
        True -> " (default)"
        False -> ""
      }
      let title =
        "Model: "
        <> preset.provider
        <> "/"
        <> preset.model
        <> ":"
        <> preset.effort
        <> suffix
      [
        i.Item("", title, "", "Select this preset", e.Choose(index)),
        ..presets(rest, index + 1)
      ]
    }
  }
}

fn extras(items: List(i.Preset)) {
  [
    i.Item(
      "/tools 2",
      "Subagent tools",
      "Ctrl+2",
      "Inspect subagent tool calls.",
      e.Edit(e.Full),
    ),
    i.Item(
      "",
      "Keyboard shortcuts",
      "?",
      "Browse shortcuts by view.",
      e.Edit(e.Help),
    ),
    i.Item(
      "",
      "Next model preset",
      "Ctrl+P",
      "Switch to the next configured preset.",
      e.Model("preset"),
    ),
    i.Item(
      "",
      "Next thinking level",
      "Shift+Tab",
      "Cycle supported thinking levels.",
      e.Model("thinking"),
    ),
    i.Item(
      "",
      "Mouse capture",
      "Alt+M",
      "Toggle terminal mouse capture.",
      e.Edit(e.ToggleMouse),
    ),
    ..presets(items, 0)
  ]
}

fn providers() {
  [
    i.Provider("EXA_API_KEY", "Exa", "dashboard.exa.ai"),
    i.Provider("DEEPSEEK_API_KEY", "DeepSeek", "platform.deepseek.com/api_keys"),
    i.Provider("OPENAI_API_KEY", "OpenAI", "platform.openai.com/api-keys"),
    i.Provider(
      "WOODPECKER_TOKEN",
      "Woodpecker",
      "Account settings → Personal access token",
    ),
  ]
}

fn provider(key: i.Key, items: List(i.Provider)) -> i.Provider {
  case items {
    [] -> i.Provider(key.name, key.name, "")
    [item, ..rest] ->
      case item.name == key.name {
        True -> item
        False -> provider(key, rest)
      }
  }
}

fn source(key: i.Key) {
  case key.environment, key.saved {
    True, True -> "environment overrides saved key"
    True, False -> "environment"
    False, True -> "saved in auth.json"
    False, False -> "not set"
  }
}

fn notice(message: String) {
  case message {
    "" -> []
    _ -> [[i.Span("warning", "  " <> message)]]
  }
}

fn listing(
  keys: List(i.Key),
  message: String,
  changed: Bool,
) -> List(List(List(i.Span))) {
  case keys {
    [] -> []
    [key, ..rest] -> {
      let all = providers()
      let item = provider(key, all)
      let mark = case key.selected {
        True -> "› "
        False -> "  "
      }
      let style = case key.selected {
        True -> "bold"
        False -> "muted"
      }
      let row = [
        i.Span("accent", mark),
        i.Span(style, item.label),
        i.Span("muted", "  " <> key.name <> "  ·  "),
        i.Span("", source(key)),
      ]
      let extra = case key.selected, message, changed, key.saved {
        False, _, _, _ -> []
        True, "", True, True -> [[i.Span("accent", "  Key saved")]]
        True, "", True, False -> [[i.Span("accent", "  Saved key deleted")]]
        _, _, _, _ -> notice(message)
      }
      [[row, ..extra], ..listing(rest, message, changed)]
    }
  }
}

fn panel(help: String, cards: List(List(List(i.Span)))) {
  i.Dialog(" API keys ", help, 2, 1, cards)
}

fn dialog(state: i.Panel) {
  case state {
    i.Closed -> panel("", [])
    i.Loading -> panel("", [[[i.Span("", "  Loading keys…")]]])
    i.Saving -> panel("", [[[i.Span("", "  Saving changes…")]]])
    i.Failed(reason) -> panel(" Esc close ", [[[i.Span("error", reason)]]])
    i.Listing(keys, message, changed) -> {
      let cards = listing(keys, message, changed)
      panel(" ↑↓ select · Enter add/replace · Del delete · Esc close ", cards)
    }

    i.Deleting(key, message) -> {
      let all = providers()
      let item = provider(key, all)
      let question =
        "  Delete the saved " <> item.label <> " key from auth.json?"
      panel(" Enter delete · Esc cancel ", [
        [[i.Span("warning", question)], ..notice(message)],
      ])
    }
    i.Editing(key, mask, message) -> {
      let all = providers()
      let item = provider(key, all)
      let action = case key.saved {
        True -> "Replace "
        False -> "Add "
      }
      panel(" Enter save · Ctrl+U clear · Esc cancel ", [
        [
          [i.Span("", "  " <> action <> item.label <> " key")],
          [i.Span("muted", "  " <> item.name <> " · " <> item.site)],
          [i.Span("", "  " <> mask), i.Span("accent", "▏")],
          ..notice(message)
        ],
      ])
    }
  }
}

fn choices(
  items: List(i.Choice),
  tail: List(List(i.Span)),
) -> List(List(i.Span)) {
  case items {
    [] -> tail
    [item, ..rest] -> {
      let label = case item.selected {
        True -> i.Span("bold", " › " <> item.label)
        False -> i.Span("muted", "   " <> item.label)
      }
      [[label, i.Span("accent", item.hint)], ..choices(rest, tail)]
    }
  }
}

type Matches =
  fn(String, String) -> Bool

fn filter(
  items: List(i.Item),
  query: String,
  contains: Matches,
  tail: List(i.Item),
) -> List(i.Item) {
  case items {
    [] -> tail
    [item, ..rest] -> {
      let label = item.command <> " " <> item.title <> " " <> item.shortcut
      let remaining = filter(rest, query, contains, tail)
      case contains(label, query) {
        True -> [item, ..remaining]
        False -> remaining
      }
    }
  }
}

fn count(items: List(i.Item), total: Int) -> Int {
  case items {
    [] -> total
    [_, ..rest] -> count(rest, total + 1)
  }
}

fn window(items: List(i.Item), index: Int, room: Int) -> List(i.Choice) {
  case items, room {
    [], _ | _, 0 -> []
    [_, ..rest], _ if index > 4 -> window(rest, index - 1, room)
    [item, ..rest], _ -> {
      let label = item.title <> "  " <> item.command
      [
        i.Choice(label, "  " <> item.shortcut, index == 0),
        ..window(rest, index - 1, room - 1)
      ]
    }
  }
}

fn selection(items: List(i.Item), index: Int) -> #(i.Selection, String) {
  case items, index {
    [], _ -> #(i.Unselected, "No matching actions")
    [item, ..], 0 -> #(i.Selected(item.action), item.help)
    [_, ..rest], _ -> selection(rest, index - 1)
  }
}

fn menu(data: i.Facts, commands: List(i.Item), contains: Matches) {
  case data.menu {
    i.Hidden -> #(i.Unselected, [])
    i.Finding -> #(i.Unselected, [
      [i.Span("muted", "   Finding project files…")],
    ])
    i.Problem(reason) -> #(i.Unselected, [[i.Span("error", reason)]])
    i.Suggestions(items) -> #(i.Unselected, choices(items, []))
    i.Palette(query, offset) -> {
      let presets = extras(data.presets)
      let extra = filter(presets, query, contains, [])
      let items = filter(commands, query, contains, extra)
      let size = count(items, 0)
      let index = case size {
        0 -> 0
        _ -> { offset % size + size } % size
      }
      let #(selected, help) = selection(items, index)
      let heading = [i.Span("accent", " Commands › "), i.Span("", query <> "▏")]
      let tail = [
        [i.Span("", "   " <> help)],
        [i.Span("muted", "   ↑↓ select · Enter run · Esc back")],
      ]
      let visible = window(items, index, 6)
      #(selected, [heading, ..choices(visible, tail)])
    }
  }
}

fn scroll(messages: String) {
  case messages {
    "0" -> i.Span("input.scrolled", "↓ Scrolled up")
    "1" -> i.Span("input.scroll-label", "↓ 1 new message")
    _ -> i.Span("input.scroll-label", "↓ " <> messages <> " new messages")
  }
}

pub fn render(data: i.Facts, contains_ignore_case: Matches) -> i.View {
  let items = commands()
  let #(selected, rows) = menu(data, items, contains_ignore_case)
  i.View(
    prefix: "",
    working: [],
    scroll: scroll(data.messages),
    hint: " · Ctrl+End",
    commands: items,
    selection: selected,
    file_marker: "@",
    menu: rows,
    providers: providers(),
    dialog: dialog(data.panel),
  )
}
