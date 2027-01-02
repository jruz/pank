import pank/accounts as a

const account_command = "/account"

const account_provider = "codex"

const account_follow_up = "continue"

fn append(first: List(item), second: List(item)) -> List(item) {
  case first {
    [] -> second
    [head, ..tail] -> [head, ..append(tail, second)]
  }
}

fn contains(items: List(String), target: String) -> Bool {
  case items {
    [] -> False
    [head, ..tail] ->
      case head == target {
        True -> True
        False -> contains(tail, target)
      }
  }
}

fn join(items: List(String), separator: String) -> String {
  case items {
    [] -> ""
    [only] -> only
    [head, ..tail] -> head <> separator <> join(tail, separator)
  }
}

fn following_in(items: List(String), active: String, first: String) -> String {
  case items {
    [] -> first
    [only] ->
      case only == active {
        True -> first
        False -> first
      }
    [head, next, ..tail] ->
      case head == active {
        True -> next
        False -> following_in([next, ..tail], active, first)
      }
  }
}

fn following(saved: List(String), active: String) -> String {
  case saved {
    [] -> active
    [first, ..] -> following_in(saved, active, first)
  }
}

fn status_for(observed: a.Observed) -> a.AccountStatus {
  case observed {
    a.ActiveAccount(name) -> a.Active(account: name)
    a.NoAccount | a.Unobserved -> a.Missing
  }
}

fn sync_observed(previous: a.Observed, next: a.Observed) -> List(a.Effect) {
  case previous == next {
    True -> []
    False -> {
      let publish =
        a.PublishAccount(provider: account_provider, status: status_for(next))
      case previous {
        a.Unobserved -> [publish]
        a.NoAccount | a.ActiveAccount(_) -> [
          publish,
          a.RefreshQuotas(provider: account_provider),
        ]
      }
    }
  }
}

fn lookup(previous: a.Observed, availability: a.Availability) -> a.Decision {
  case availability {
    a.ReadFailed(_) -> {
      let synced = sync_observed(previous, a.NoAccount)
      let notice =
        a.Notify(message: "Cannot read saved accounts. Check auth.json.")
      let effects = append(synced, [notice])
      a.Decision(state: a.NoAccount, effects: effects)
    }
    a.Unavailable ->
      a.Decision(
        state: a.NoAccount,
        effects: sync_observed(previous, a.NoAccount),
      )
    a.Available(active, _) -> {
      let next = a.ActiveAccount(name: active)
      a.Decision(state: next, effects: sync_observed(previous, next))
    }
  }
}

fn select_account(
  previous: a.Observed,
  availability: a.Availability,
  requested: String,
  can_continue: Bool,
) -> a.Decision {
  case availability {
    a.ReadFailed(_) -> {
      let synced = sync_observed(previous, a.NoAccount)
      let notice =
        a.Notify(message: "Cannot read saved accounts. Check auth.json.")
      let effects = append(synced, [notice])
      a.Decision(state: a.NoAccount, effects: effects)
    }
    a.Unavailable -> {
      let synced = sync_observed(previous, a.NoAccount)
      let notice =
        a.Notify(message: "No saved accounts. Use /login to sign in.")
      let effects = append(synced, [notice])
      a.Decision(state: a.NoAccount, effects: effects)
    }
    a.Available(active, saved) ->
      switch_available(previous, active, saved, requested, can_continue)
  }
}

fn switch_available(
  previous: a.Observed,
  active: String,
  saved: List(String),
  requested: String,
  can_continue: Bool,
) -> a.Decision {
  let target = case requested == "" {
    True -> following(saved, active)
    False -> requested
  }
  case contains(saved, target), target == active {
    False, _ -> {
      let current = a.ActiveAccount(name: active)
      let names = join(saved, ", ")
      let notice = "Unknown account " <> target <> ". Saved accounts: " <> names
      let synced = sync_observed(previous, current)
      let effects = append(synced, [a.Notify(message: notice)])
      a.Decision(state: current, effects: effects)
    }
    True, True -> {
      let current = a.ActiveAccount(name: active)
      let notice = "Account " <> active <> " is already active."
      let synced = sync_observed(previous, current)
      let effects = append(synced, [a.Notify(message: notice)])
      a.Decision(state: current, effects: effects)
    }
    True, False -> {
      let next = a.ActiveAccount(name: target)
      let base = [
        a.SelectAccount(name: target),
        a.PublishAccount(
          provider: account_provider,
          status: a.Active(account: target),
        ),
        a.RefreshQuotas(provider: account_provider),
        a.Notify(message: "Account switched: " <> active <> " -> " <> target),
      ]
      let effects = with_continuation(base, can_continue)
      a.Decision(state: next, effects: effects)
    }
  }
}

fn with_continuation(
  base: List(a.Effect),
  can_continue: Bool,
) -> List(a.Effect) {
  case can_continue {
    True -> append(base, [a.Submit(text: account_follow_up)])
    False -> base
  }
}

pub fn handle(input: a.Input) -> a.Decision {
  case input.event {
    a.Command("/login", "") ->
      a.Decision(input.state, [
        a.Subscriptions(
          provider: account_provider,
          label: "OpenAI",
          authorize: "https://auth.openai.com/oauth/authorize?codex_cli_simplified_flow=true&id_token_add_organizations=true&originator=codex_cli_rs",
          redirect: "http://localhost:1455/auth/callback",
          scope: "openid profile email offline_access",
        ),
      ])
    a.SessionStart | a.TurnStart -> lookup(input.state, input.availability)
    a.Command(command, arguments) ->
      case command == account_command {
        True ->
          select_account(
            input.state,
            input.availability,
            arguments,
            input.can_continue,
          )
        False -> a.Decision(state: input.state, effects: [])
      }
  }
}
