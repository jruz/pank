import pank/editor as e
import pank/input as i
import pank/modal as m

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
      "",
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
      "Raise thinking level",
      "Alt+Up",
      "Increase reasoning effort.",
      i.RunShortcut(e.Model("thinking-up")),
    ),
    i.Item(
      "",
      "Lower thinking level",
      "Alt+Down",
      "Decrease reasoning effort.",
      i.RunShortcut(e.Model("thinking-down")),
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
    i.Provider("OPENAI_API_KEY", "OpenAI (API)", "platform.openai.com/api-keys"),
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

fn panel(actions: List(m.Shortcut), cards: List(List(List(i.Span)))) {
  i.Dialog(m.view("API keys", actions), i.NoFocus, cards)
}

fn key_focus(keys: List(i.Key), index: Int) {
  case keys {
    [] -> i.NoFocus
    [key, ..rest] ->
      case key.selected {
        True -> i.Focused(index)
        False -> key_focus(rest, index + 1)
      }
  }
}

fn identity(account: i.Account) {
  case account.email {
    "" -> account.name
    email -> email <> "  ·  " <> account.name
  }
}

fn account_rows(items: List(i.Account), message: String, index: Int) {
  case items {
    [] -> #([], index, True)
    [item, ..rest] -> {
      let #(cards, focus, add) = account_rows(rest, message, index + 1)
      let active = case item.active {
        True -> "  Active"
        False -> ""
      }
      let #(marker, style, extra, selected, adding) = case item.selected {
        True -> #("› ", "bold", notice(message), index, False)
        False -> #("  ", "", [], focus, add)
      }
      let row = [
        i.Span("accent", marker),
        i.Span(style, identity(item)),
        i.Span("accent", active),
      ]
      #([[row, ..extra], ..cards], selected, adding)
    }
  }
}

fn add_card(cards, add) {
  case cards {
    [] -> [add]
    [head, ..tail] -> [head, ..add_card(tail, add)]
  }
}

fn subscription(title, actions, rows) {
  i.Dialog(m.view(title, actions), i.NoFocus, [rows])
}

fn dialog(state: i.Panel) {
  case state {
    i.ReadingAccounts ->
      subscription("Subscriptions", [], [
        [i.Span("muted", "  Reading accounts…")],
      ])
    i.UpdatingAccounts ->
      subscription("Subscriptions", [], [[i.Span("muted", "  Saving changes…")]])
    i.Subscriptions(label, count, message) -> {
      let #(status, action) = case count {
        "0" -> #("Not connected", "sign in")
        n -> #("Connected · " <> n, "manage")
      }
      subscription("Subscriptions", [m.Open(action), m.Close], [
        [
          i.Span("accent", "› "),
          i.Span("bold", label),
          i.Span("muted", "  " <> status),
        ],
        ..notice(message)
      ])
    }
    i.Accounts(label, items, message) -> {
      let #(rows, index, adding) = account_rows(items, message, 0)
      let #(prefix, keys, extra) = case adding {
        True -> #("› ", [m.Choose, m.Open("sign in"), m.Back], notice(message))
        False -> #(
          "  ",
          [
            m.Choose,
            m.Open("switch"),
            m.Notice("r rename"),
            m.Notice("d logout"),
            m.Back,
          ],
          [],
        )
      }
      let add = [[i.Span("accent", prefix <> "+ Add account")], ..extra]
      i.Dialog(m.view(label, keys), i.Focused(index), add_card(rows, add))
    }
    i.Logout(label, item) ->
      subscription(label, [m.Open("log out"), m.Cancel], [
        [i.Span("warning", "  Log out of " <> identity(item) <> "?")],
        [i.Span("muted", "  Only this account will be removed from Pank.")],
      ])
    i.RenameAccount(label, item, draft, message) ->
      subscription(label, [m.Save, m.Cancel], [
        [i.Span("muted", "  Rename " <> identity(item))],
        [i.Span("", "  " <> draft), i.Span("accent", "▏")],
        ..notice(message)
      ])
    i.SigningIn(label, message) ->
      subscription(
        label,
        [m.Notice("o open browser"), m.Notice("c copy URL"), m.Cancel],
        [
          [i.Span("", "  Waiting for browser authorization…")],
          ..notice(message)
        ],
      )
    i.RetryLogin(label, message) ->
      subscription(label, [m.Open("retry"), m.Back], [
        [i.Span("error", "  " <> message)],
      ])
    i.Closed -> panel([], [])
    i.Loading -> panel([], [[[i.Span("", "  Loading keys…")]]])
    i.Saving -> panel([], [[[i.Span("", "  Saving changes…")]]])
    i.Failed(reason) -> panel([m.Close], [[[i.Span("error", reason)]]])
    i.Listing(keys, message, changed) -> {
      let cards = listing(keys, message, changed)
      i.Dialog(
        m.view("API keys", [
          m.Select,
          m.Fullscreen,
          m.EditKey,
          m.DeleteKey,
          m.Close,
        ]),
        key_focus(keys, 0),
        cards,
      )
    }

    i.Deleting(key, message) -> {
      let all = providers()
      let item = provider(key, all)
      let question =
        "  Delete the saved " <> item.label <> " key from auth.json?"
      panel([m.ConfirmDelete, m.Cancel], [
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
      panel([m.Save, m.Clear, m.Cancel], [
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

fn results(items: List(i.Item), index: Int) -> List(i.Choice) {
  case items {
    [] -> []
    [item, ..rest] -> {
      let label = item.title <> "  " <> item.command
      [
        i.Choice(label, "  " <> item.shortcut, index == 0),
        ..results(rest, index - 1)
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

fn cards(rows: List(List(i.Span))) {
  case rows {
    [] -> []
    [row, ..rest] -> [[row], ..cards(rest)]
  }
}

fn suggestions(menu: i.Menu) {
  case menu {
    i.Hidden | i.Palette(_, _) -> []
    i.Finding -> [[i.Span("muted", "   Finding project files…")]]
    i.Problem(reason) -> [[i.Span("error", reason)]]
    i.Suggestions(items) -> choices(items, [])
  }
}

fn menu(data: i.Facts, commands: List(i.Item), contains: Matches) {
  case data.menu {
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
      let heading = " Commands › " <> query <> "▏ "
      let visible = results(items, index)
      let rows = choices(visible, [[i.Span("", "   " <> help)]])
      let focus = case size, index {
        0, _ -> i.NoFocus
        _, n -> i.Focused(n)
      }
      #(selected, [], i.Dialog(m.picker(heading, m.Run), focus, cards(rows)))
    }
    _ -> #(i.Unselected, suggestions(data.menu), dialog(data.panel))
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
  let #(selected, rows, panel) = menu(data, items, contains_ignore_case)
  i.View(
    prefix: "",
    working: case data.mode {
      "reading" -> [
        i.Span(
          "muted",
          "Esc exit · j/k messages · J/K lines · gg/G jump · e fork",
        ),
      ]
      "fork" -> [i.Span("muted", "Esc cancel · Enter fork and send")]
      _ -> []
    },
    scroll: case data.mode {
      "reading" -> i.Span("input.scrolled", "CONVERSATION")
      "fork" -> i.Span("input.scrolled", "EDIT FORK")
      _ -> scroll(data.messages)
    },
    hint: case data.mode {
      "reading" | "fork" -> ""
      _ -> " · Ctrl+End"
    },
    selection: selected,
    file_marker: "@",
    menu: rows,
    providers: providers(),
    dialog: panel,
  )
}
