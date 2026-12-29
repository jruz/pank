import pank/config as c

pub fn settings() -> c.Settings {
  let builder_model = c.preset("codex/builder-model:medium")
  let review_model = c.preset("codex/review-model:high")
  let builder =
    c.subagent("builder", "Build fixture", builder_model, ["read", "edit"])
  let reviewer =
    c.subagent("reviewer", "Review task", review_model, [
      "read",
    ])
  c.Settings(
    ..c.defaults(),
    system_prompt: "Main fixture",
    load_agents_md: c.NoAgentsMd,
    subagents: [c.Subagent(..builder, load_agents_md: c.AllAgentsMd), reviewer],
  )
}
