new WebSocket("/reload").addEventListener("message", () => location.reload());

const { scenarios, theme: production } = await (
  await fetch("/scenarios.json")
).json();
const entries = Object.entries(scenarios);
const groups = Object.groupBy(entries, ([name]) =>
  name.slice(0, name.lastIndexOf(".")),
);
const terminal = {
  background: "#0e1117",
  foreground: "#e4e4e4",
  darkgray: "#a1a1a1",
  cyan: "#56b6c2",
  yellow: "#e5c07b",
  red: "#ff8890",
  white: "#ffffff",
};
const current = Object.fromEntries(
  Object.entries(production.colors).map(([name, value]) => [
    name,
    Object.hasOwn(terminal, value) ? terminal[value] : value,
  ]),
);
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

const ansi = Object.keys(terminal);
const modifiers = ["bold", "italic", "underline", "strike"];
const paint = (fg = "", bg = "", ...flags) => ({
  fg,
  bg,
  ...Object.fromEntries(modifiers.map((key) => [key, flags.includes(key)])),
});
const targets = () =>
  Object.fromEntries(
    Object.entries(production.targets).map(([name, attributes]) => {
      const style = paint();
      attributes.forEach((attribute) => {
        if (typeof attribute === "string")
          style[attribute.toLowerCase()] = true;
        else if (attribute.Foreground) style.fg = attribute.Foreground;
        else if (attribute.Background) style.bg = attribute.Background;
      });
      return [name, style];
    }),
  );
const spec = (style) =>
  [
    style.fg && "fg:" + style.fg,
    style.bg && "bg:" + style.bg,
    ...modifiers.filter((key) => style[key]),
  ]
    .filter(Boolean)
    .join(" ");
const initial = () => ({
  theme: "Current",
  tab: "Scenarios",
  target: Object.keys(production.targets)[0],
  colors: {
    Current: { ...terminal, ...current },
    Harbor: { ...terminal, ...current, ...harbor },
    "Catppuccin Mocha": { ...terminal, ...current, ...mocha },
  },
  targets: {
    Current: targets(),
    Harbor: targets(),
    "Catppuccin Mocha": targets(),
  },
  scenario: "All scenarios",
});
const defaults = initial();
const slug = (name) => name.toLowerCase().replaceAll(" ", "-");
const options = (names) =>
  Object.fromEntries(names.map((name) => [slug(name), name]));
const choices = {
  theme: options(Object.keys(defaults.colors)),
  scenario: options([defaults.scenario, ...Object.keys(scenarios)]),
  tab: options(["Scenarios", "Colors", "Targets"]),
  target: options(Object.keys(defaults.targets.Current)),
};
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
          if (
            !["fg", "bg"].includes(part) ||
            ![...names, ...ansi, "reset"].includes(color)
          )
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
          color: fg === "reset" ? palette.value.foreground : palette.value[fg],
          backgroundColor: palette.value[bg],
          fontWeight: bold ? "bold" : "normal",
          fontStyle: italic ? "italic" : "normal",
          textDecoration: [underline && "underline", strike && "line-through"]
            .filter(Boolean)
            .join(" "),
        },
      };
    };
    const binding = (name) => {
      if (Object.hasOwn(theme.value, name)) return target(name);
      if (name === "bold") return { style: { fontWeight: "bold" } };
      if (name.startsWith("#")) return { style: { color: name } };
      return { style: { color: palette.value[name] } };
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
    const style = Vue.computed(() =>
      Object.fromEntries(
        Object.entries(palette.value).map(([key, color]) => [
          `--${key}`,
          color,
        ]),
      ),
    );
    const reset = () => {
      Object.assign(ui, initial());
      invalid.value = "";
      history.replaceState(null, "", location.pathname);
    };
    const previews = Vue.computed(() =>
      ui.scenario === defaults.scenario
        ? entries
        : [[ui.scenario, scenarios[ui.scenario]]],
    );
    return {
      ui,
      invalid,
      linkLabel,
      copyLink,
      choices,
      palette,
      style,
      groups,
      previews,
      binding,
      reset,
      tab,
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
    };
  },
}).mount("#app");
