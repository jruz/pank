import pank/editor as e
import pank/input as i

fn command_items(items: List(i.Command)) -> List(i.Item) {
  case items {
    [] -> []
    [cmd, ..rest] -> [
      i.Item(cmd.name, cmd.title, cmd.shortcut, cmd.help, i.RunCommand(cmd.id)),
      ..command_items(rest)
    ]
  }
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
        i.Item(
          "",
          title,
          "",
          "Select this preset",
          i.RunShortcut(e.Choose(index)),
        ),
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
      i.RunShortcut(e.Edit(e.Full)),
    ),
    i.Item(
      "",
      "Keyboard shortcuts",
      "?",
      "Browse shortcuts by view.",
      i.RunShortcut(e.Edit(e.Help)),
    ),
    i.Item(
      "",
      "Next model preset",
      "Ctrl+P",
      "Switch to the next configured preset.",
      i.RunShortcut(e.Model("preset")),
    ),
    i.Item(
      "",
      "Next thinking level",
      "Shift+Tab",
      "Cycle supported thinking levels.",
      i.RunShortcut(e.Model("thinking")),
    ),
    i.Item(
      "",
      "Mouse capture",
      "Alt+M",
      "Toggle terminal mouse capture.",
      i.RunShortcut(e.Edit(e.ToggleMouse)),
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
  let items = command_items(data.commands)
  let #(selected, rows) = menu(data, items, contains_ignore_case)
  i.View(
    prefix: "",
    working: [],
    scroll: scroll(data.messages),
    hint: " · Ctrl+End",
    selection: selected,
    file_marker: "@",
    menu: rows,
    providers: providers(),
    dialog: dialog(data.panel),
  )
}
