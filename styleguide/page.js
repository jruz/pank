new WebSocket("/reload").addEventListener("message", () => location.reload());

const current = {
  message: "#191919",
  panel: "#262626",
  code: "#2d3340",
  text: "#e4e4e4",
  muted: "#a1a1a1",
  border: "#8ab4f8",
  accent: "#8ab4f8",
  keyword: "#c6a0f6",
  string: "#b1d68b",
  number: "#efb080",
  warning: "#e5c07b",
  background: "#0e1117",
  foreground: "#e4e4e4",
  darkgray: "#a1a1a1",
  cyan: "#56b6c2",
  yellow: "#e5c07b",
  red: "#ff8890",
};

const harbor = {
  message: "#234c70",
  panel: "#181f2b",
  code: "#0c121c",
  text: "#edf4ff",
  muted: "#aebfd2",
  border: "#65c7bb",
  accent: "#92dcff",
  keyword: "#d2afff",
  string: "#80e2b4",
  number: "#ffb887",
  warning: "#ffcf74",
  background: "#0e1117",
  foreground: "#edf4ff",
  darkgray: "#aebfd2",
  cyan: "#65c7bb",
  yellow: "#ffcf74",
  red: "#ff8890",
};

const mocha = {
  message: "#45475a",
  panel: "#1e1e2e",
  code: "#11111b",
  text: "#cdd6f4",
  muted: "#a6adc8",
  border: "#b4befe",
  accent: "#89b4fa",
  keyword: "#cba6f7",
  string: "#a6e3a1",
  number: "#fab387",
  warning: "#f9e2af",
  background: "#181825",
  foreground: "#cdd6f4",
  darkgray: "#9399b2",
  cyan: "#94e2d5",
  yellow: "#f9e2af",
  red: "#f38ba8",
};

const ansi = ["background", "foreground", "darkgray", "cyan", "yellow", "red"];
const modifiers = ["bold", "italic", "underline", "strike"];
const paint = (fg = "", bg = "", ...flags) => ({
  fg,
  bg,
  ...Object.fromEntries(modifiers.map((key) => [key, flags.includes(key)])),
});
const tools = (prefix) => ({
  [prefix + ".name"]: paint("accent", "", "bold"),
  [prefix + ".command"]: paint(),
  [prefix + ".duration"]: paint("muted"),
  [prefix + ".success"]: paint("string"),
  [prefix + ".error"]: paint("number", "", "bold"),
  [prefix + ".running"]: paint("number"),
});
const targets = (agent) => ({
  "chat.user.background": paint("", "message"),
  "chat.user.text": paint("text"),
  "chat.agent.background": paint("", "panel"),
  "chat.agent.text": paint("text"),
  "chat.heading": paint("accent", "", "bold"),
  "chat.subheading": paint("keyword", "", "bold"),
  "chat.inline_code": paint("accent"),
  "chat.bold": paint("", "", "bold"),
  "chat.italic": paint("", "", "italic"),
  "chat.strike": paint("", "", "strike"),
  "chat.bullet": paint("accent"),
  "chat.link_label": paint("", "", "bold"),
  "chat.link": paint("accent", "", "underline"),
  "chat.quote": paint("muted", "", "italic"),
  "chat.code.background": paint("", "code"),
  "chat.code.language": paint("muted", "", "italic"),
  "chat.table.header": paint("accent", "", "bold"),
  "chat.table.border": paint("muted"),
  "syntax.type": paint("string"),
  "syntax.operator": paint("keyword"),
  "syntax.punctuation": paint("muted"),
  "syntax.property": paint("accent"),
  "syntax.variable": paint("text"),
  "syntax.text": paint("text"),
  "syntax.function": paint("accent"),
  "syntax.keyword": paint("keyword"),
  "syntax.number": paint("number"),
  "syntax.string": paint("string"),
  "syntax.comment": paint("muted"),
  "activity.spinner": paint("accent"),
  "activity.reasoning": paint("accent"),
  "activity.agent": paint(agent),
  ...tools("activity.tool"),
  "input.border": paint("border"),
  "input.text": paint("text"),
  "input.scroll-label": paint("accent"),
  ...tools("tools"),
  "messages.hint": paint("warning"),
  "messages.error": paint("danger"),
  "messages.cache": paint("warning"),
  "status.label": paint("subtle"),
  "status.value": paint("text"),
  "status.meter": paint("meter"),
  "status.warning": paint("warning"),
  "status.error": paint("danger"),
});
const colors = (palette) => ({
  ...palette,
  lavender: "#cba6f7",
  danger: palette.red,
  subtle: palette.darkgray,
  meter: palette.cyan,
});
const spec = (style) =>
  [
    style.fg && "fg:" + style.fg,
    style.bg && "bg:" + style.bg,
    ...modifiers.filter((key) => style[key]),
  ]
    .filter(Boolean)
    .join(" ");
const panels = {
  Chat: [],
  Tools: ["Tools · Main", "↑↓ scroll · Ctrl+O output · Esc close · ? help"],
  Agents: [
    "Tools · Subagents",
    "↑↓ scroll · Ctrl+O output · Esc close · ? help",
  ],
  Context: [
    "Context: 2 of 3 turns active · 284k of 400k tokens left after the last request",
    "↑↓ select · Space omit or restore · Esc close · ? help",
  ],
  Sessions: [
    "Sessions · 3",
    "Type to filter · ↑↓ select · Enter resume · Esc cancel",
  ],
  Help: ["Help · Keyboard shortcuts", "↑↓ scroll · Esc back"],
};

const snippets = {
  Scheme: [
    ["comment", "; Duration in seconds\n"],
    ["punctuation", "("],
    ["keyword", "if"],
    " ",
    ["punctuation", "("],
    ["operator", "<"],
    " ",
    ["variable", "seconds"],
    " ",
    ["number", "1"],
    ["punctuation", ")"],
    "\n    ",
    ["punctuation", "("],
    ["function", "format-ms"],
    " ",
    ["variable", "seconds"],
    ["punctuation", ")"],
    "\n    ",
    ["punctuation", "("],
    ["function", "string-append"],
    " ",
    ["punctuation", "("],
    ["function", "tenths"],
    " ",
    ["variable", "seconds"],
    ["punctuation", ")"],
    " ",
    ["string", '"s"'],
    ["punctuation", "))"],
  ],
  Rust: [
    ["keyword", "fn"],
    " ",
    ["function", "elapsed"],
    ["punctuation", "("],
    ["variable", "ms"],
    ["punctuation", ":"],
    " ",
    ["type", "u64"],
    ["punctuation", ")"],
    " ",
    ["operator", "->"],
    " ",
    ["type", "String"],
    " ",
    ["punctuation", "{"],
    "\n    ",
    ["keyword", "if"],
    " ",
    ["variable", "ms"],
    " ",
    ["operator", "<"],
    " ",
    ["number", "1000"],
    " ",
    ["punctuation", "{"],
    "\n        ",
    ["function", "format"],
    ["operator", "!"],
    ["punctuation", "("],
    ["string", '"{ms}ms"'],
    ["punctuation", ")"],
    "\n    ",
    ["punctuation", "}"],
    " ",
    ["keyword", "else"],
    " ",
    ["punctuation", "{"],
    "\n        ",
    ["function", "format"],
    ["operator", "!"],
    ["punctuation", "("],
    ["string", '"{:.1}s"'],
    ["punctuation", ","],
    " ",
    ["variable", "ms"],
    " ",
    ["keyword", "as"],
    " ",
    ["type", "f64"],
    " ",
    ["operator", "/"],
    " ",
    ["number", "1000.0"],
    ["punctuation", ")"],
    "\n    ",
    ["punctuation", "}"],
    "\n",
    ["punctuation", "}"],
  ],
  CSS: [
    ["punctuation", "."],
    "duration ",
    ["punctuation", "{"],
    "\n  ",
    ["property", "color"],
    ["punctuation", ":"],
    " ",
    ["function", "var"],
    ["punctuation", "("],
    ["variable", "--muted"],
    ["punctuation", ");"],
    "\n  ",
    ["property", "padding-inline"],
    ["punctuation", ":"],
    " ",
    ["function", "clamp"],
    ["punctuation", "("],
    ["number", "4px"],
    ["punctuation", ","],
    " ",
    ["number", "1vw"],
    ["punctuation", ","],
    " ",
    ["number", "12px"],
    ["punctuation", ");"],
    "\n",
    ["punctuation", "}"],
  ],
};

const sections = {
  Conversation: [
    "You",
    "Pank",
    ...Object.keys(snippets),
    "Emphasis",
    "Subheading",
    "Recipe",
    "Link",
    "List",
    "Table",
    "Quote",
    "Follow-up",
    "Queued",
    "Failed",
    "Notice",
    "CI card",
  ],
  Notifications: ["Hint", "Error", "Cache timer", "Expired"],
  Activity: ["Spinner", "Agent name"],
  Input: ["Scroll label"],
};

const layouts = {
  Default: {
    mode: "inline",
    fields: [
      { name: "Model", hideLabel: true, value: "codex/gpt-6.3-astra:high" },
      { name: "Context", meter: 29, color: "accent", value: "29%" },
      { name: "5h", meter: 74, color: "accent", value: "74%" },
      { name: "7d", meter: 32, color: "warning", value: "32%" },
      { name: "Cache miss", hideLabel: true },
      { name: "Agents", value: "1" },
      { name: "Account", value: "work" },
    ],
  },
  Mine: {
    mode: "grid",
    fields: [
      { name: "Context", meter: 29, color: "accent", value: "29% (116k)" },
      { name: "Model", value: "gpt-6.3-astra" },
      { name: "5h", meter: 74, color: "accent", value: "74% (2h 17m)" },
      { name: "Cache", meter: 94, color: "accent", value: "94% (109k)" },
      { name: "Thinking", value: "high" },
      { name: "7d", meter: 32, value: "32% (3d 8h)", color: "warning" },
      { name: "PLAN.md", meter: 60, color: "accent", value: "60% (12/20)" },
      { name: "Hooks", value: "" },
      { name: "Path", value: "~/dev/projects/pank" },
      { name: "Account", value: "work", color: "accent" },
      { name: "Process", value: "1" },
      { name: "Agents", value: "1", color: "warning" },
    ],
  },
};

const initial = () => ({
  theme: "Current",
  tab: "Elements",
  target: "activity.agent",
  colors: {
    Current: colors(current),
    Harbor: colors(harbor),
    "Catppuccin Mocha": colors(mocha),
  },
  targets: {
    Current: targets("accent"),
    Harbor: targets("keyword"),
    "Catppuccin Mocha": targets("keyword"),
  },
  view: "Chat",
  layout: "Mine",
  output: true,
  phase: "Tool call",
  state: "Running",
  pipeline: "Running",
  visible: [
    "You",
    "Pank",
    ...Object.keys(snippets),
    "Emphasis",
    "Subheading",
    "Recipe",
    "Link",
    "List",
    "Follow-up",
    "CI card",
    "Spinner",
    "Agent name",
    "Model",
    "Context",
    "5h",
    "7d",
    "Cache",
    "Thinking",
    "PLAN.md",
    "Hooks",
    "Path",
    "Process",
    "Account",
    "Agents",
  ],
});

const defaults = initial();
const phases = [
  "Tool call",
  "Reasoning",
  "Streaming",
  "Waiting for subagent",
  "Idle",
];
const pipelines = {
  Pending: "status.warning",
  Running: "tools.name",
  "✓ Passed": "tools.success",
  "✗ Failed": "messages.error",
  "Monitoring unavailable": "status.warning",
};
const slug = (name) => name.toLowerCase().replaceAll(" ", "-");
const options = (names) =>
  Object.fromEntries(names.map((name) => [slug(name), name]));
const choices = {
  theme: options(Object.keys(defaults.colors)),
  view: options(Object.keys(panels)),
  layout: options(Object.keys(layouts)),
  tab: options(["Elements", "Colors", "Targets"]),
  target: options(Object.keys(defaults.targets.Current)),
  phase: options(phases),
  state: options(["Running", "Success", "Failed"]),
  output: { on: true, off: false },
  pipeline: {
    pending: "Pending",
    running: "Running",
    passed: "✓ Passed",
    failed: "✗ Failed",
    unavailable: "Monitoring unavailable",
  },
};
const indicators = ["Cache miss", "Unread", "CI", "Retrying"];
const toggles = options([
  ...Object.values(sections).flat(),
  ...Object.values(layouts).flatMap((layout) =>
    layout.fields.map((field) => field.name),
  ),
  ...indicators,
]);
const names = Object.keys(defaults.colors.Current).filter(
  (name) => !ansi.includes(name),
);
const editable = Object.keys(defaults.colors).filter(
  (name) => name !== "Current",
);

const restore = (ui, params) => {
  const invalid = [];
  Object.entries(choices).forEach(([key, values]) => {
    if (!params.has(key)) return;
    const value = slug(params.get(key));
    if (Object.hasOwn(values, value)) ui[key] = values[value];
    else invalid.push(key);
  });
  const visible = new Set(ui.visible);
  ["show", "hide"].forEach((key) => {
    params
      .getAll(key)
      .flatMap((value) => value.split(","))
      .forEach((value) => {
        const name = slug(value);
        if (!Object.hasOwn(toggles, name)) return invalid.push(key);
        if (key === "show") visible.add(toggles[name]);
        else visible.delete(toggles[name]);
      });
  });
  ui.visible = [...visible];
  editable.forEach((theme) => {
    const prefix = slug(theme) + ".";
    Object.keys(ui.colors[theme]).forEach((name) => {
      const key = prefix + "color." + name;
      if (!params.has(key)) return;
      const hex = params.get(key);
      if (/^[0-9a-f]{6}$/i.test(hex)) ui.colors[theme][name] = "#" + hex;
      else invalid.push(key);
    });
    Object.keys(ui.targets[theme]).forEach((name) => {
      const key = prefix + name;
      if (!params.has(key)) return;
      const style = paint();
      const valid = params
        .get(key)
        .split(" ")
        .filter(Boolean)
        .every((token) => {
          if (modifiers.includes(token)) {
            style[token] = true;
            return true;
          }
          const [part, color] = token.split(":");
          if (!["fg", "bg"].includes(part) || !names.includes(color))
            return false;
          style[part] = color;
          return true;
        });
      if (valid) ui.targets[theme][name] = style;
      else invalid.push(key);
    });
  });
  return invalid.join(", ");
};

const previewUrl = (ui) => {
  const url = new URL(location.pathname, location.origin);
  const params = url.searchParams;
  Object.entries(choices).forEach(([key, values]) => {
    if (ui[key] !== defaults[key])
      params.set(
        key,
        Object.keys(values).find((name) => values[name] === ui[key]),
      );
  });
  Object.entries(toggles).forEach(([slug, name]) => {
    const visible = ui.visible.includes(name);
    if (visible !== defaults.visible.includes(name))
      params.append(visible ? "show" : "hide", slug);
  });
  editable.forEach((theme) => {
    const prefix = slug(theme) + ".";
    Object.entries(ui.colors[theme]).forEach(([name, value]) => {
      if (value !== defaults.colors[theme][name])
        params.set(prefix + "color." + name, value.slice(1));
    });
    Object.entries(ui.targets[theme]).forEach(([name, style]) => {
      const value = spec(style);
      if (value !== spec(defaults.targets[theme][name]))
        params.set(prefix + name, value);
    });
  });
  return url.href;
};

Vue.createApp({
  setup() {
    const ui = Vue.reactive(initial());
    const invalid = Vue.ref(restore(ui, new URLSearchParams(location.search)));
    const address = Vue.computed(() => previewUrl(ui));
    Vue.watch(address, (href, _, cleanup) => {
      const timer = setTimeout(() => history.replaceState(null, "", href), 80);
      cleanup(() => clearTimeout(timer));
    });
    const linkLabel = Vue.ref("Copy link");
    const copyLink = async () => {
      linkLabel.value = "Copying…";
      try {
        await navigator.clipboard.writeText(address.value);
        linkLabel.value = "Copied";
        setTimeout(() => (linkLabel.value = "Copy link"), 1600);
      } catch (error) {
        linkLabel.value = `Copy failed: ${error.name}`;
      }
    };
    const selected = Vue.toRef(ui, "target");
    const tab = Vue.toRef(ui, "tab");
    const palette = Vue.computed(() => ui.colors[ui.theme]);
    const theme = Vue.computed(() => ui.targets[ui.theme]);
    const editing = Vue.computed(() => theme.value[selected.value]);
    const target = (name) => {
      const { fg, bg, bold, italic, underline, strike } = theme.value[name];
      return {
        "data-target": name,
        style: {
          color: palette.value[fg],
          backgroundColor: palette.value[bg],
          fontWeight: bold ? "bold" : "normal",
          fontStyle: italic ? "italic" : "normal",
          textDecoration: [underline && "underline", strike && "line-through"]
            .filter(Boolean)
            .join(" "),
        },
      };
    };
    const status = (role) =>
      ui.layout === "Default"
        ? target("status." + role)
        : {
            "data-ansi": {
              label: "darkgray",
              value: "foreground",
              meter: "cyan",
              warning: "yellow",
              error: "red",
            }[role],
          };
    const gleam = Vue.computed(() =>
      [
        "import pank/theme as t",
        "",
        "pub fn render() -> List(t.Declaration) {",
        "  [",
        ...names.map(
          (name) => `    t.Color("${name}", "${palette.value[name]}"),`,
        ),
        ...Object.entries(theme.value).map(([name, style]) => {
          const attributes = [
            style.fg && `t.Foreground("${style.fg}")`,
            style.bg && `t.Background("${style.bg}")`,
            style.bold && "t.Bold",
            style.italic && "t.Italic",
            style.underline && "t.Underline",
            style.strike && "t.Strike",
          ].filter(Boolean);
          return `    t.Target("${name}", [${attributes.join(", ")}]),`;
        }),
        "  ]",
        "}",
      ].join("\n"),
    );
    const hover = Vue.ref(null);
    const notice = Vue.ref(null);
    const inspectable = "[data-target],[data-ansi]";
    const copyTarget = async (event) => {
      const node = event.target.closest(inspectable);
      if (!node || !window.getSelection().isCollapsed) return;
      const name = node.dataset.target ?? node.dataset.ansi;
      if (node.dataset.target) selected.value = name;
      const message = Vue.reactive({
        x: Math.max(8, Math.min(event.clientX + 12, window.innerWidth - 274)),
        y: Math.max(8, event.clientY - 54),
        text: `Copying ${name}`,
      });
      notice.value = message;
      try {
        await navigator.clipboard.writeText(name);
        message.text = `Copied ${name}`;
      } catch (error) {
        message.text = `${error.name}: couldn’t copy ${name}`;
      }
      setTimeout(() => {
        if (notice.value === message) notice.value = null;
      }, 1800);
    };
    const point = ({ target, clientX, clientY }) => {
      const node = target.closest(inspectable);
      if (!node) {
        hover.value = null;
        return;
      }
      const name = node.dataset.target;
      hover.value = {
        name: name ?? "Mine · ANSI",
        description: name
          ? spec(theme.value[name]) || "Inherit"
          : node.dataset.ansi,
        x: Math.min(clientX + 14, window.innerWidth - 260),
        y: clientY > window.innerHeight - 130 ? clientY - 112 : clientY + 16,
      };
    };
    const spinning = Vue.computed(
      () => ui.phase !== "Idle" && ui.visible.includes("Spinner"),
    );
    const reasoning = Vue.computed(() => ui.phase === "Reasoning");
    const style = Vue.computed(() =>
      Object.fromEntries(
        Object.entries(palette.value).map(([key, color]) => [
          `--${key}`,
          color,
        ]),
      ),
    );
    const show = (name) => ui.visible.includes(name);
    const reset = () => {
      Object.assign(ui, initial());
      invalid.value = "";
      history.replaceState(null, "", location.pathname);
    };
    const layout = Vue.computed(() => layouts[ui.layout]);
    const groups = Vue.computed(() => ({
      ...sections,
      "Status line": [
        ...new Set([
          ...layout.value.fields.map((field) => field.name),
          ...indicators,
        ]),
      ],
    }));
    return {
      ui,
      invalid,
      linkLabel,
      copyLink,
      choices,
      pipelines,
      palette,
      style,
      panels,
      snippets,
      groups,
      show,
      reset,
      tab,
      layout,
      layouts,
      target,
      status,
      names,
      ansi,
      theme,
      editing,
      selected,
      modifiers,
      gleam,
      spec,
      hover,
      copyTarget,
      notice,
      point,
      spinning,
      reasoning,
    };
  },
}).mount("#app");
