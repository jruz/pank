import pank/listener as l
import pank/sources

pub fn register() -> l.Registration {
  l.Registered("idle", [
    l.Sessions,
    l.Turns,
    l.Settlement,
    l.Workers,
    l.Prompts,
  ])
}

fn reason_name(reason: l.StartReason) -> String {
  case reason {
    l.Startup -> "startup"
    l.New -> "new"
    l.Resume -> "resume"
    l.Handoff -> "handoff"
  }
}

fn origin_name(origin: l.TurnOrigin) -> String {
  case origin {
    l.User -> "user"
    l.Compact -> "compact"
    l.Summary -> "summary"
    l.Continuation -> "continuation"
    l.WorkerNotice -> "worker_notice"
  }
}

fn outcome_name(outcome: l.Outcome) -> String {
  case outcome {
    l.Done -> "done"
    l.Cancelled -> "cancelled"
    l.Failed -> "failed"
  }
}

fn worker_state_name(state: l.WorkerState) -> String {
  case state {
    l.WorkerSpawned -> "spawned"
    l.WorkerResumed -> "resumed"
    l.WorkerCompleted -> "completed"
    l.WorkerCancelled -> "cancelled"
    l.WorkerFailed -> "failed"
    l.WorkerClosed -> "closed"
  }
}

fn prompt_name(kind: l.PromptKind) -> String {
  case kind {
    l.ApiKeys -> "api_keys"
    l.LogViewer -> "log_viewer"
    l.Modal -> "modal"
    l.Palette -> "palette"
  }
}

fn publish(name: String, value: String) -> l.Effect {
  l.Publish(name, sources.Text(value))
}

pub fn update(state: String, event: l.Event) -> l.Update {
  case event {
    l.Opened(reason) -> {
      let label = reason_name(reason)
      l.Updated(label, [publish("session", label)])
    }
    l.Attached(active) ->
      case active {
        True -> l.Updated("attached", [publish("session", "attached")])
        False -> l.Updated("idle", [publish("session", "idle")])
      }
    l.Closing -> l.Updated("closing", [l.Withdraw("prompt")])
    l.TurnStarted(origin) -> {
      let label = origin_name(origin)
      l.Updated(label, [publish("origin", label)])
    }
    l.AttemptFinished(outcome) -> {
      let label = outcome_name(outcome)
      l.Updated(state, [publish("attempt", label)])
    }
    l.TurnFinished(outcome) -> {
      let label = outcome_name(outcome)
      l.Updated(state, [publish("turn", label)])
    }
    l.AgentSettled(origin, outcome) -> {
      let label = origin_name(origin) <> ":" <> outcome_name(outcome)
      l.Updated(label, [publish("settled", label)])
    }
    l.WorkerTransition(_, role, worker_state, _) -> {
      let label = role <> ":" <> worker_state_name(worker_state)
      l.Updated(state, [publish("worker", label)])
    }
    l.PromptOpened(kind) -> {
      let label = prompt_name(kind)
      l.Updated(state, [publish("prompt", label)])
    }
    l.PromptClosed(_) -> l.Updated(state, [l.Withdraw("prompt")])
    l.Invoke(_, _, _, _)
    | l.ToolSettled(_, _, _)
    | l.Elapsed(_)
    | l.Denied(_) -> l.Updated(state, [])
  }
}
