import pank/interface as i
import pank/status

fn hint(prompt: i.Prompt) -> String {
  case prompt.armed, prompt.working, prompt.mode {
    "true", _, _ -> "Confirm exit with Ctrl-C"
    "workers", _, _ -> "Press Esc to stop subagents"
    "jobs", _, _ -> "Press Esc to stop background jobs"
    _, True, _ -> ""
    _, _, "palette" -> "Choose a command"
    _, _, "sessions" -> "Choose a session"
    _, _, "context" -> "Select context turns"
    _, _, _ -> ""
  }
}

pub fn render(prompt: i.Prompt) -> i.Interface {
  i.Interface(
    complete: i.Tools,
    settled: i.Hidden,
    internal_role: "developer",
    reference: "/reference",
    resume: "/resume",
    roster: "/subagents",
    worker_limit: 10,
    border: "Rounded",
    loading: "",
    error_color: "red",
    interrupt_workers: "Press Esc again to stop all subagents (%count%)",
    interrupt: "Press Esc again to stop background jobs",
    selection: "Native selection | Alt+M to scroll",
    selection_style: "REVERSED",
    pending: ["muted", "italic"],
    overflow: " ↑ %above%  ↓ %below%  Alt+PgUp/PgDn or wheel",
    failed: "Not delivered: %reason%",
    copied: "Selection sent to the terminal clipboard",
    exit: "Press Ctrl-C again to exit",
    closing: "Closing Pank. Stopping any background jobs and subagents…",
    cancelled: " [cancelled]",
    prompt: hint(prompt),
  )
}

fn compact(reason: String, tokens: i.Tokens) -> String {
  let suffix = case tokens {
    i.Unknown -> ""
    i.Count(n) if n < 1000 -> " · " <> status.number(n) <> " tokens"
    i.Count(n) -> " · " <> status.number({ n + 500 } / 1000) <> "k tokens"
  }
  "Context compacted " <> reason <> suffix
}

pub fn feedback(event: i.Event) -> String {
  case event {
    i.Reloaded(detail) -> "Instructions reloaded. " <> detail
    i.Reload(detail) -> "Reload failed; instructions unchanged: " <> detail
    i.Sessions(detail) -> "Cannot list sessions: " <> detail
    i.Reference(detail) -> "Cannot reference: " <> detail <> "\n"
    i.Resume(detail) -> "Cannot resume: " <> detail <> "\n"
    i.Checkpoint(detail) ->
      "Could not checkpoint; session unchanged: " <> detail <> "\n"
    i.Reset(detail) | i.Handoff(detail) ->
      "Session unchanged: " <> detail <> "\n"
    i.Startup(detail) -> detail <> ". Starting fresh.\n"
    i.Selection(detail) -> "Cannot save selection: " <> detail <> "\n"
    i.Save(detail) -> "\nCannot save conversation: " <> detail
    i.Recovered(detail) ->
      "Summary interrupted. Continuing from saved session: " <> detail <> "\n"
    i.Transferred(detail) ->
      "Handoff complete. Previous session: " <> detail <> "\n"
    i.Manual(tokens) -> compact("via /compact", tokens)
    i.Agent(tokens) -> compact("by agent", tokens)
    i.Budget(tokens) -> compact("at budget limit", tokens)
    i.Oversized ->
      "Message text and current state exceed the context budget. Nothing was removed. Use /reference-this to continue in a new session that can read this one."
    i.Steered -> "Handoff cancelled by steering. Session unchanged.\n"
    i.Summary -> "Handoff failed. Session unchanged.\n"
    i.Turn -> "Choose a completed turn: /omit N or /restore N."
  }
}
