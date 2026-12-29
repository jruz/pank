import pank/config as c

pub fn settings() -> c.Settings {
  let builder_model = c.preset("codex/builder-model:low")
  let builder =
    c.subagent("builder", "Esc fixture", builder_model, [
      "read",
      "background",
      "bash",
    ])
  c.Settings(
    ..c.defaults(),
    spinner: True,
    system_prompt: "Main fixture",
    subagents: [c.Subagent(..builder, load_agents_md: c.NoAgentsMd)],
  )
}
