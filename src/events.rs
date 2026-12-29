use crate::{
    operation::{self, Change},
    provider,
    steering::{self, Steering},
};
use serde_json::Value;
use std::collections::BTreeMap;
use tokio::sync::{mpsc, oneshot, watch};

const NAMES: [&str; 23] = [
    "agent_settled",
    "attempt_end",
    "command",
    "session_start",
    "session_compact",
    "session_compact_failed",
    "session_end",
    "turn_start",
    "turn_end",
    "message",
    "model_change",
    "thinking_level_select",
    "prompt_closed",
    "prompt_opened",
    "request_accepted",
    "job_start",
    "job_end",
    "response",
    "timer",
    "tool_start",
    "tool_end",
    "tool_progress",
    "worker_transition",
];

#[derive(Debug, thiserror::Error)]
#[error("Extension host stopped: {0}")]
pub struct Error(String);

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Cancelled,
    Done,
    Error,
}

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    Agent,
    Budget,
    Handoff,
    Manual,
}

#[derive(serde::Serialize)]
#[serde(tag = "reason", content = "error", rename_all = "snake_case")]
pub enum CompactFailure {
    Cancelled,
    Error(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StartReason {
    New,
    Resume,
    Startup,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnOrigin {
    Compact,
    Continuation,
    User,
    WorkerNotice,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerState {
    Cancelled,
    Closed,
    Completed,
    Failed,
    Resumed,
    Spawned,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptKind {
    ApiKeys,
    LogViewer,
    Modal,
    Palette,
}

#[derive(serde::Serialize)]
#[serde(tag = "name", rename_all = "snake_case")]
pub enum Event {
    AgentSettled {
        origin: TurnOrigin,
        outcome: Outcome,
    },
    AttemptEnd {
        outcome: Outcome,
    },
    Command {
        arguments: String,
        command: String,
    },
    JobEnd {
        id: u64,
        notice: Option<String>,
        outcome: String,
    },
    JobStart {
        command: String,
        id: u64,
    },
    Message {
        role: &'static str,
        text: String,
    },
    ModelChange {
        model: String,
        provider: String,
        thinking: String,
    },

    PromptClosed {
        kind: PromptKind,
    },
    PromptOpened {
        kind: PromptKind,
    },
    RequestAccepted,
    Response {
        body: Value,
        failure: Option<&'static str>,
        key: String,
        retry_after: Option<u64>,
        status: Option<u16>,
    },
    SessionCompact {
        trigger: Trigger,
        tokens: Option<u32>,
    },
    SessionCompactFailed {
        trigger: Trigger,
        #[serde(flatten)]
        failure: CompactFailure,
    },
    SessionEnd,
    SessionStart {
        reason: StartReason,
    },
    ThinkingLevelSelect {
        model: String,
        provider: String,
        thinking: String,
    },
    Timer {
        key: String,
    },
    ToolEnd {
        call: String,
        output: String,
        status: Value,
        tool: String,
    },
    ToolProgress {
        call: String,
        elapsed: f32,
        index: usize,
        status: &'static str,
        tool: String,
    },
    ToolStart {
        arguments: Value,
        call: String,
        tool: String,
    },
    TurnEnd {
        outcome: Outcome,
    },
    TurnStart {
        origin: TurnOrigin,
    },
    WorkerTransition {
        active: u32,
        id: String,
        role: String,
        state: WorkerState,
    },
}

pub type Notice = crate::exchange::Notice;

pub enum Action {
    Cancel,
    Notice(Notice),
    Steer(String),
    SteerTurn(String),
}

#[derive(Clone)]
pub struct Delivery {
    pub name: String,
    pub payload: Value,
    pub source: Emitter,
    pub turn: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Registration(u64);
#[derive(Clone)]
pub enum Offer {
    Hidden(String),
    Listener {
        definition: Value,
        name: String,
        endpoint: crate::listeners::registry::Endpoint,
    },
    Missing {
        prefix: String,
    },
    Tool {
        definition: Value,
        name: String,
        registration: Registration,
    },
}

pub enum Command {
    Call {
        arguments: String,
        name: String,
        registration: Registration,
        reply: oneshot::Sender<Result<String, String>>,
    },
    Event(Box<Delivery>),
    Receive {
        registration: Registration,
        name: String,
        reply: oneshot::Sender<Result<String, String>>,
        response: Value,
    },
    Settle(oneshot::Sender<()>),
    Tools {
        reply: oneshot::Sender<Vec<Offer>>,
        reserved: std::collections::BTreeSet<String>,
    },
}

#[derive(Clone)]
pub struct Bus {
    pub commands: mpsc::UnboundedSender<Command>,
    pub listeners: crate::listeners::registry::Factory,
    pub notices: mpsc::UnboundedSender<Notice>,
    pub renewals: watch::Sender<BTreeMap<String, u64>>,
}

#[derive(Clone)]
pub struct Choice {
    pub context: Option<u32>,
    pub provider: provider::Provider,
}

#[derive(Clone, Default)]
pub struct Emitter {
    agent: String,
    bus: Option<Bus>,
    cancelled: watch::Sender<Option<u64>>,
    catalog: watch::Sender<Vec<Offer>>,
    listeners: Option<crate::listeners::registry::Link>,
    model: watch::Sender<Option<Choice>>,
    session: String,
    steering: Steering,
    turn: watch::Sender<u64>,
}

pub struct Progress {
    emitter: Emitter,
    outcome: Outcome,
}

pub type Turn = scopeguard::ScopeGuard<Progress, fn(Progress)>;

#[must_use]
pub fn known(name: &str) -> bool {
    NAMES.contains(&name)
}

#[must_use]
pub fn channel(
    directory: &std::path::Path,
    session: &pank_gleam::Session,
    commands: mpsc::UnboundedSender<Command>,
    notices: mpsc::UnboundedSender<Notice>,
) -> Bus {
    Bus {
        commands,
        listeners: crate::listeners::registry::factory(directory, session),
        notices,
        renewals: watch::Sender::default(),
    }
}

#[must_use]
pub fn emitter(bus: Option<Bus>, agent: String, session: String, steering: Steering) -> Emitter {
    let turn = watch::Sender::default();
    let listeners = bus.as_ref().map(|bus| {
        let destination = crate::listeners::registry::Session {
            main: agent == "main",
            id: session.clone(),
            notices: bus.notices.clone(),
            steering: steering.clone(),
            turn: turn.subscribe(),
        };
        crate::listeners::registry::connect(&bus.listeners, destination)
    });
    Emitter {
        agent,
        bus,
        listeners,
        session,
        steering,
        turn,
        ..Emitter::default()
    }
}

#[must_use]
pub fn agent(emitter: &Emitter) -> &str {
    &emitter.agent
}

#[must_use]
pub fn session(emitter: &Emitter) -> &str {
    &emitter.session
}

#[must_use]
pub fn bus(emitter: &Emitter) -> Option<Bus> {
    emitter.bus.clone()
}

fn payload(emitter: &Emitter, event: &Event) -> serde_json::Result<(String, Value)> {
    let mut data = serde_json::to_value(event)?;
    let name = data
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| serde::ser::Error::custom("missing event name"))?;
    for (key, text) in [("agent", &emitter.agent), ("session", &emitter.session)] {
        if let Some(fields) = data.as_object_mut() {
            let field = key.to_owned();
            let value = text.as_str().into();
            fields.insert(field, value);
        }
    }
    Ok((name, data))
}

#[must_use]
pub fn listener_view(emitter: &Emitter) -> crate::listeners::registry::View {
    let link = emitter.listeners.as_ref();
    crate::listeners::registry::view(link)
}

fn listener_outcome(outcome: Outcome) -> pank_gleam::contracts::listener::Outcome {
    match outcome {
        Outcome::Cancelled => pank_gleam::contracts::listener::Outcome::Cancelled,
        Outcome::Done => pank_gleam::contracts::listener::Outcome::Done,
        Outcome::Error => pank_gleam::contracts::listener::Outcome::Failed,
    }
}

fn listener_origin(origin: TurnOrigin) -> pank_gleam::contracts::listener::TurnOrigin {
    match origin {
        TurnOrigin::User => pank_gleam::contracts::listener::TurnOrigin::User,
        TurnOrigin::Compact => pank_gleam::contracts::listener::TurnOrigin::Compact,
        TurnOrigin::Continuation => pank_gleam::contracts::listener::TurnOrigin::Continuation,
        TurnOrigin::WorkerNotice => pank_gleam::contracts::listener::TurnOrigin::WorkerNotice,
    }
}

fn listener_reason(reason: StartReason) -> pank_gleam::contracts::listener::StartReason {
    match reason {
        StartReason::Startup => pank_gleam::contracts::listener::StartReason::Startup,
        StartReason::New => pank_gleam::contracts::listener::StartReason::New,
        StartReason::Resume => pank_gleam::contracts::listener::StartReason::Resume,
    }
}

fn listener_worker(state: WorkerState) -> pank_gleam::contracts::listener::WorkerState {
    match state {
        WorkerState::Spawned => pank_gleam::contracts::listener::WorkerState::Spawned,
        WorkerState::Resumed => pank_gleam::contracts::listener::WorkerState::Resumed,
        WorkerState::Completed => pank_gleam::contracts::listener::WorkerState::Completed,
        WorkerState::Cancelled => pank_gleam::contracts::listener::WorkerState::Cancelled,
        WorkerState::Failed => pank_gleam::contracts::listener::WorkerState::Failed,
        WorkerState::Closed => pank_gleam::contracts::listener::WorkerState::Closed,
    }
}

fn listener_prompt(kind: PromptKind) -> pank_gleam::contracts::listener::PromptKind {
    match kind {
        PromptKind::ApiKeys => pank_gleam::contracts::listener::PromptKind::ApiKeys,
        PromptKind::LogViewer => pank_gleam::contracts::listener::PromptKind::LogViewer,
        PromptKind::Modal => pank_gleam::contracts::listener::PromptKind::Modal,
        PromptKind::Palette => pank_gleam::contracts::listener::PromptKind::Palette,
    }
}

fn lifecycle(link: &crate::listeners::registry::Link, event: &Event) {
    use crate::listeners::registry;
    let signal = match event {
        Event::SessionStart { reason } => {
            let mapped = listener_reason(*reason);
            registry::Signal::Open(mapped)
        }
        Event::TurnStart { origin } => {
            let mapped = listener_origin(*origin);
            registry::Signal::Start(mapped)
        }
        Event::AttemptEnd { outcome } => {
            let mapped = listener_outcome(*outcome);
            registry::Signal::Attempt(mapped)
        }
        Event::TurnEnd { outcome } => {
            let mapped = listener_outcome(*outcome);
            registry::Signal::Finish(mapped)
        }
        Event::AgentSettled { origin, outcome } => {
            let mapped_origin = listener_origin(*origin);
            let mapped_outcome = listener_outcome(*outcome);
            registry::Signal::Settled(mapped_origin, mapped_outcome)
        }
        Event::WorkerTransition {
            active,
            id,
            role,
            state,
        } => {
            let mapped_state = listener_worker(*state);
            registry::Signal::Worker {
                active: *active,
                id: id.clone(),
                role: role.clone(),
                state: mapped_state,
            }
        }
        Event::PromptOpened { kind } => {
            let mapped = listener_prompt(*kind);
            registry::Signal::PromptOpened(mapped)
        }
        Event::PromptClosed { kind } => {
            let mapped = listener_prompt(*kind);
            registry::Signal::PromptClosed(mapped)
        }
        Event::ToolEnd {
            call, tool, status, ..
        } => {
            let outcome = match status.as_str() {
                Some("success") => Outcome::Done,
                Some("cancelled") => Outcome::Cancelled,
                _ => Outcome::Error,
            };
            registry::Signal::ToolSettled {
                call: call.clone(),
                name: tool.clone(),
                outcome: listener_outcome(outcome),
            }
        }
        Event::RequestAccepted => registry::Signal::Accepted,
        Event::Message { role: "user", text } => {
            let body = text.clone();
            registry::Signal::Submitted(body)
        }
        Event::SessionEnd => registry::Signal::Close,
        Event::SessionCompact { .. }
        | Event::SessionCompactFailed { .. }
        | Event::Command { .. }
        | Event::JobEnd { .. }
        | Event::JobStart { .. }
        | Event::Message { .. }
        | Event::ModelChange { .. }
        | Event::ThinkingLevelSelect { .. }
        | Event::Response { .. }
        | Event::Timer { .. }
        | Event::ToolStart { .. }
        | Event::ToolProgress { .. } => return,
    };
    registry::emit(link, signal);
}

pub fn emit(emitter: &Emitter, event: &Event) {
    if let Some(link) = &emitter.listeners {
        lifecycle(link, event);
    }
    let Some(bus) = &emitter.bus else {
        return;
    };
    let (name, data) = match payload(emitter, event) {
        Ok(encoded) => encoded,
        Err(error) => {
            tracing::error!(%error);
            return;
        }
    };
    let delivery = Box::new(Delivery {
        name,
        payload: data,
        source: emitter.clone(),
        turn: *emitter.turn.borrow(),
    });
    let command = Command::Event(delivery);
    if let Err(error) = bus.commands.send(command) {
        tracing::error!(%error);
    }
}

pub async fn compaction<E, Attempt>(
    emitter: &Emitter,
    trigger: Trigger,
    tokens: Option<u32>,
    attempt: Attempt,
) -> Result<(), E>
where
    E: std::fmt::Display,
    Attempt: Future<Output = Result<(), E>>,
{
    let mut outcome = scopeguard::guard(CompactFailure::Cancelled, |failure| {
        let event = Event::SessionCompactFailed { trigger, failure };
        emit(emitter, &event);
    });
    if let Err(error) = attempt.await {
        let message = error.to_string();
        *outcome = CompactFailure::Error(message);
        return Err(error);
    }
    scopeguard::ScopeGuard::into_inner(outcome);
    let event = Event::SessionCompact { trigger, tokens };
    emit(emitter, &event);
    Ok(())
}

pub fn progress(emitter: &Emitter, tool: &str, change: &Change) {
    let event = Event::ToolProgress {
        call: change.call.clone(),
        elapsed: operation::elapsed(&change.operation).as_secs_f32(),
        index: change.index,
        status: operation::state(&change.operation),
        tool: tool.to_owned(),
    };
    emit(emitter, &event);
}

pub fn select_model(emitter: &Emitter, provider: &provider::Provider, context: Option<u32>) {
    update_model(emitter, None, provider, context);
}

pub fn update_model(
    emitter: &Emitter,
    explicit_previous: Option<&provider::Provider>,
    provider: &provider::Provider,
    context: Option<u32>,
) {
    enum Change {
        Model,
        None,
        Setting,
        Thinking,
    }
    let mut change = Change::None;
    emitter.model.send_if_modified(|current| {
        let prior = explicit_previous.or_else(|| current.as_ref().map(|choice| &choice.provider));
        if prior == Some(provider) {
            return false;
        }
        change = match prior {
            Some(previous)
                if previous.name == provider.name && previous.model == provider.model =>
            {
                if previous.effort == provider.effort {
                    Change::Setting
                } else {
                    Change::Thinking
                }
            }
            _ => Change::Model,
        };
        let next = Choice {
            context,
            provider: provider.clone(),
        };
        *current = Some(next);
        true
    });
    match change {
        Change::Model => {
            let event = Event::ModelChange {
                provider: provider.name.clone(),
                model: provider.model.clone(),
                thinking: provider::thinking_text(&provider.effort).to_owned(),
            };
            emit(emitter, &event);
        }
        Change::Thinking => {
            let event = Event::ThinkingLevelSelect {
                provider: provider.name.clone(),
                model: provider.model.clone(),
                thinking: provider::thinking_text(&provider.effort).to_owned(),
            };
            emit(emitter, &event);
        }
        Change::None | Change::Setting => {}
    }
}

pub async fn reselected(emitter: &Emitter, active: &provider::Provider) -> Result<Choice, Error> {
    let mut selections = emitter.model.subscribe();
    let selection = selections
        .wait_for(|current| {
            current.as_ref().is_some_and(|choice| {
                choice.provider.name != active.name || choice.provider.model != active.model
            })
        })
        .await
        .map_err(stopped)?;
    selection
        .clone()
        .ok_or_else(|| stopped("no model selected"))
}

#[must_use]
pub fn renewal(emitter: &Emitter, provider: &str) -> Option<u64> {
    let bus = emitter.bus.as_ref()?;
    bus.renewals.borrow().get(provider).copied()
}

pub async fn renewed(
    emitter: &Emitter,
    provider: &str,
    observed: Option<u64>,
) -> Result<(), Error> {
    let Some(bus) = &emitter.bus else {
        return std::future::pending().await;
    };
    let mut renewals = bus.renewals.subscribe();
    renewals
        .wait_for(|current| current.get(provider).copied() != observed)
        .await
        .map_err(stopped)?;
    Ok(())
}

fn conclude(progress: Progress) {
    let Progress { emitter, outcome } = progress;
    steering::end_turn(&emitter.steering);
    emit(&emitter, &Event::TurnEnd { outcome });
}

pub fn begin_turn(emitter: &Emitter, origin: TurnOrigin) -> Turn {
    emitter.turn.send_modify(|current| *current += 1);
    let turn = *emitter.turn.borrow();
    steering::begin_turn(&emitter.steering, turn);
    emit(emitter, &Event::TurnStart { origin });
    let progress = Progress {
        emitter: emitter.clone(),
        outcome: Outcome::Cancelled,
    };
    scopeguard::guard(progress, conclude)
}

pub fn end_turn(mut turn: Turn, outcome: Outcome) {
    turn.outcome = outcome;
}

pub async fn cancelled(emitter: &Emitter) {
    let turn = *emitter.turn.borrow();
    let mut requests = emitter.cancelled.subscribe();
    if let Err(error) = requests.wait_for(|request| *request == Some(turn)).await {
        tracing::error!(%error);
    }
}

pub fn apply(delivery: &Delivery, action: Action) {
    let source = &delivery.source;
    match action {
        Action::Cancel => {
            let turn = Some(delivery.turn);
            source.cancelled.send_replace(turn);
        }
        Action::Notice(notice) => {
            if let Some(bus) = &source.bus {
                notify(bus, notice);
            }
        }
        Action::Steer(message) => steering::push(&source.steering, message),
        Action::SteerTurn(message) => {
            steering::push_to_turn(&source.steering, delivery.turn, message);
        }
    }
}

pub fn notify(bus: &Bus, notice: Notice) {
    if let Notice::Quotas(provider) = &notice {
        let name = provider.clone();
        bus.renewals
            .send_modify(|current| *current.entry(name).or_default() += 1);
    }
    if let Err(error) = bus.notices.send(notice) {
        tracing::error!(%error);
    }
}

fn stopped(error: impl std::fmt::Display) -> Error {
    let reason = error.to_string();
    Error(reason)
}

async fn ask<T>(
    emitter: &Emitter,
    command: impl FnOnce(oneshot::Sender<T>) -> Command,
) -> Result<Option<T>, Error> {
    let Some(bus) = &emitter.bus else {
        return Ok(None);
    };
    let (sender, reply) = oneshot::channel();
    let request = command(sender);
    bus.commands.send(request).map_err(stopped)?;
    let answer = reply.await.map_err(stopped)?;
    let received = Some(answer);
    Ok(received)
}

pub async fn settle(emitter: &Emitter) -> Result<(), Error> {
    ask(emitter, Command::Settle).await?;
    Ok(())
}

pub fn registration() -> Registration {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    Registration(number)
}
#[must_use]
pub fn accepted(emitter: &Emitter) -> Vec<Offer> {
    emitter.catalog.borrow().clone()
}
fn reserve(
    link: &crate::listeners::registry::Link,
    mut names: std::collections::BTreeSet<String>,
    offers: &[Offer],
) {
    for offer in offers {
        if let Offer::Tool { name, .. } | Offer::Hidden(name) = offer {
            let key = name.clone();
            names.insert(key);
        }
    }
    crate::listeners::registry::reserve(link, names);
}
pub fn publish(
    emitter: &Emitter,
    offers: Vec<Offer>,
    reserved: std::collections::BTreeSet<String>,
) {
    if let Some(link) = &emitter.listeners {
        reserve(link, reserved, &offers);
    }
    emitter.catalog.send_replace(offers);
}
pub async fn tools(
    emitter: &Emitter,
    mut reserved: std::collections::BTreeSet<String>,
) -> Result<Vec<Offer>, Error> {
    let mut definitions = Vec::new();
    if let Some(link) = &emitter.listeners {
        let initial = reserved.clone();
        let previous = accepted(emitter);
        reserve(link, initial, &previous);
        for (name, definition, endpoint) in crate::listeners::registry::tools(link)
            .await
            .map_err(Error)?
        {
            let key = name.clone();
            reserved.insert(key);
            let offer = Offer::Listener {
                name,
                definition,
                endpoint,
            };
            definitions.push(offer);
        }
    }
    let registered = ask(emitter, |reply| Command::Tools { reply, reserved }).await?;
    if let Some(offers) = registered {
        definitions.extend(offers);
    }
    Ok(definitions)
}

pub async fn invoke(
    emitter: &Emitter,
    registration: Registration,
    name: String,
    arguments: String,
) -> Result<String, String> {
    call(emitter, registration, name, arguments)
        .await
        .map_err(|error| error.to_string())?
}

async fn call(
    emitter: &Emitter,
    registration: Registration,
    name: String,
    arguments: String,
) -> Result<Result<String, String>, Error> {
    let answer = ask(emitter, |reply| Command::Call {
        registration,
        arguments,
        name,
        reply,
    })
    .await?;
    answer.ok_or_else(|| stopped("not connected"))
}
