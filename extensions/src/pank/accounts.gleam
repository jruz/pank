pub type Observed {
  Unobserved
  NoAccount
  ActiveAccount(name: String)
}

pub type Availability {
  Unavailable
  Available(active: String, saved: List(String))
  ReadFailed(reason: String)
}

pub type Event {
  SessionStart
  TurnStart
  Command(command: String, arguments: String)
}

pub type Input {
  Input(
    state: Observed,
    event: Event,
    availability: Availability,
    can_continue: Bool,
  )
}

pub type AccountStatus {
  Missing
  Active(account: String)
}

pub type Effect {
  PublishAccount(provider: String, status: AccountStatus)
  SelectAccount(name: String)
  RefreshQuotas(provider: String)
  Notify(message: String)
  Submit(text: String)
  Subscriptions(
    provider: String,
    label: String,
    authorize: String,
    redirect: String,
    scope: String,
  )
}

pub type Decision {
  Decision(state: Observed, effects: List(Effect))
}
