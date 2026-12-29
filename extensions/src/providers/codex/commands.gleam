import pank/commands as c

pub fn refresh() -> c.Command {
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
  )
}
