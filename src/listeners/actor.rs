use pank_gleam::contracts::sources::Facts as CustomFacts;
use pank_gleam::{
    Error,
    contracts::{
        self,
        listener::{
            Effect, Event, Outcome, PromptKind, Reply, Request, Scope, StartReason, Subscription,
            TurnOrigin, WorkerState,
        },
    },
    domain, host,
};
use std::{collections::BTreeMap, future, pin::Pin, time::Duration};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::{self, Sleep},
};

pub const CAPACITY: usize = 64;

pub struct Setup {
    pub caller: domain::ExtensionId,
    pub errors: mpsc::Sender<String>,
    pub facts: watch::Sender<CustomFacts>,
    pub feature: contracts::Feature<Request, Reply>,
    pub state: String,
    pub subscriptions: Vec<Subscription>,
}

type Response = Result<serde_json::Value, String>;
struct Invocation {
    event: Event,
    reply: oneshot::Sender<Response>,
}
#[derive(Clone)]
pub struct Endpoint(mpsc::Sender<Invocation>);

pub struct Actor {
    endpoint: Endpoint,
    events: mpsc::Sender<Lifecycle>,
    stop: watch::Sender<bool>,
}

pub type Turn = watch::Receiver<()>;

#[derive(Clone)]
pub enum Lifecycle {
    Attached(Option<Turn>),
    AttemptFinished(Outcome),
    Closing,
    Finished(Outcome),
    Opened(StartReason),
    PromptClosed(PromptKind),
    PromptOpened(PromptKind),
    Settled(TurnOrigin, Outcome),
    Started(TurnOrigin, Turn),
    ToolSettled {
        call: String,
        name: String,
        outcome: Outcome,
    },
    WorkerTransition {
        active: u32,
        id: String,
        role: String,
        state: WorkerState,
    },
}

struct Delivery {
    event: Event,
    turn: Option<Turn>,
}

enum Pending {
    Denied,
    Timer(Pin<Box<Sleep>>, Option<Turn>),
}

type Action = (Option<Turn>, Effect);
type Timers = BTreeMap<String, Pending>;

pub struct Prepared {
    setup: Setup,
    timers: Timers,
}

struct Changes {
    facts: CustomFacts,
    pending: Timers,
}

pub fn endpoint(actor: &Actor) -> Endpoint {
    actor.endpoint.clone()
}
pub async fn invoke(endpoint: &Endpoint, event: Event) -> Response {
    let (reply, response) = oneshot::channel();
    let invocation = Invocation { event, reply };
    endpoint
        .0
        .try_send(invocation)
        .map_err(|error| format!("Tool queue: {error}"))?;
    response
        .await
        .map_err(|error| format!("Tool registration retired: {error}"))?
}
fn delivery(lifecycle: Lifecycle) -> Delivery {
    let (event, turn) = match lifecycle {
        Lifecycle::ToolSettled {
            call,
            name,
            outcome,
        } => (
            Event::ToolSettled {
                call,
                name,
                outcome,
            },
            None,
        ),
        Lifecycle::Opened(reason) => (Event::Opened(reason), None),
        Lifecycle::Attached(turn) => {
            let active = turn.is_some();
            (Event::Attached(active), turn)
        }
        Lifecycle::Started(origin, turn) => (Event::TurnStarted(origin), Some(turn)),
        Lifecycle::AttemptFinished(outcome) => (Event::AttemptFinished(outcome), None),
        Lifecycle::Finished(outcome) => (Event::TurnFinished(outcome), None),
        Lifecycle::Settled(origin, outcome) => (Event::AgentSettled(origin, outcome), None),
        Lifecycle::WorkerTransition {
            active,
            id,
            role,
            state,
        } => (
            Event::WorkerTransition {
                id,
                role,
                state,
                active,
            },
            None,
        ),
        Lifecycle::PromptOpened(kind) => (Event::PromptOpened(kind), None),
        Lifecycle::PromptClosed(kind) => (Event::PromptClosed(kind), None),
        Lifecycle::Closing => (Event::Closing, None),
    };
    Delivery { event, turn }
}

pub async fn prepare(mut setup: Setup, initial: Lifecycle) -> Result<Prepared, Error> {
    let mut timers = Timers::new();
    let input = delivery(initial);
    if subscribed(&setup.subscriptions, &input.event) {
        let (_owner, stop) = watch::channel(false);
        update(&mut setup, input, &mut timers, &stop).await?;
    }
    Ok(Prepared { setup, timers })
}

pub fn start(prepared: Prepared, backlog: &[Lifecycle]) -> Result<Actor, String> {
    let (events, inbox) = mpsc::channel(CAPACITY);
    let (stop, cancellation) = watch::channel(false);
    let (sender, calls) = mpsc::channel(CAPACITY);
    let endpoint = Endpoint(sender);
    let actor = Actor {
        endpoint,
        events,
        stop,
    };
    for event in backlog {
        let pending = event.clone();
        send(&actor, pending)?;
    }
    let task = listen(prepared, inbox, calls, cancellation);
    tokio::spawn(task);
    Ok(actor)
}

pub fn send(actor: &Actor, event: Lifecycle) -> Result<(), String> {
    if matches!(event, Lifecycle::Closing) {
        return actor.stop.send(true).map_err(|error| error.to_string());
    }
    actor
        .events
        .try_send(event)
        .map_err(|error| format!("Listener queue: {error}"))
}

async fn completion(timers: &mut Timers) -> Delivery {
    let first = timers.iter_mut().min_by_key(|(_, pending)| match pending {
        Pending::Denied => None,
        Pending::Timer(sleep, _) => {
            let at = sleep.deadline();
            Some(at)
        }
    });
    let Some((key, pending)) = first else {
        return future::pending().await;
    };
    let key = key.clone();
    let name = key.clone();
    let (event, turn) = match pending {
        Pending::Denied => (Event::Denied(name), None),
        Pending::Timer(sleep, turn) => {
            sleep.await;
            (Event::Elapsed(name), turn.take())
        }
    };
    timers.remove(&key);
    Delivery { event, turn }
}

async fn next(
    inbox: &mut mpsc::Receiver<Lifecycle>,
    stop: &mut watch::Receiver<bool>,
    timers: &mut Timers,
) -> Option<Delivery> {
    let event = tokio::select! {
        biased;
        _ = stop.changed() => {
            if !*stop.borrow() {
                return None;
            }
            inbox.close();
            inbox.recv().await.unwrap_or(Lifecycle::Closing)
        }
        event = inbox.recv() => event.or_else(|| (*stop.borrow()).then_some(Lifecycle::Closing))?,
        reply = completion(timers) => return Some(reply),
    };
    if matches!(
        event,
        Lifecycle::Opened(_)
            | Lifecycle::Started(_, _)
            | Lifecycle::Finished(_)
            | Lifecycle::Closing
    ) {
        timers.retain(|_, pending| !matches!(pending, Pending::Timer(_, Some(_))));
    }
    let input = delivery(event);
    Some(input)
}

fn subscribed(subscriptions: &[Subscription], event: &Event) -> bool {
    match event {
        Event::Opened(_) | Event::Attached(_) | Event::Closing => subscriptions
            .iter()
            .any(|item| matches!(item, Subscription::Sessions)),
        Event::TurnStarted(_) | Event::AttemptFinished(_) | Event::TurnFinished(_) => subscriptions
            .iter()
            .any(|item| matches!(item, Subscription::Turns)),
        Event::AgentSettled(_, _) => subscriptions
            .iter()
            .any(|item| matches!(item, Subscription::Settlement)),
        Event::WorkerTransition { .. } => subscriptions
            .iter()
            .any(|item| matches!(item, Subscription::Workers)),
        Event::PromptOpened(_) | Event::PromptClosed(_) => subscriptions
            .iter()
            .any(|item| matches!(item, Subscription::Prompts)),
        Event::Elapsed(_) | Event::Denied(_) => true,
        Event::ToolSettled { .. } => subscriptions.contains(&Subscription::ToolOutcomes),
        Event::Invoke { .. } => false,
    }
}

async fn listen(
    prepared: Prepared,
    inbox: mpsc::Receiver<Lifecycle>,
    calls: mpsc::Receiver<Invocation>,
    mut stop: watch::Receiver<bool>,
) {
    let cancellation = stop.clone();
    let task = process(prepared, inbox, calls, cancellation);
    tokio::select! {
        biased;
        Err(_) = stop.wait_for(|closing| *closing) => (),
        () = task => (),
    }
}

async fn process(
    prepared: Prepared,
    mut inbox: mpsc::Receiver<Lifecycle>,
    mut calls: mpsc::Receiver<Invocation>,
    mut stop: watch::Receiver<bool>,
) {
    let Prepared {
        mut setup,
        mut timers,
    } = prepared;
    loop {
        let input = tokio::select! {biased;
        event=next(&mut inbox,&mut stop,&mut timers)=>{let Some(input)=event else {break;};input},
        Some(call)=calls.recv()=>{respond(&mut setup,call,&mut timers,&stop).await;continue;}
        };
        let owner = input.turn.as_ref();
        if matches!(input.event, Event::Elapsed(_)) && expired(owner) {
            continue;
        }
        let closing = matches!(input.event, Event::Closing);
        if subscribed(&setup.subscriptions, &input.event)
            && let Err(error) = update(&mut setup, input, &mut timers, &stop).await
        {
            let reason = error.to_string();
            if let Err(disconnected) = setup.errors.send(reason).await {
                tracing::debug!(%disconnected);
                break;
            }
        }
        if closing {
            break;
        }
    }
}

async fn respond(
    setup: &mut Setup,
    call: Invocation,
    timers: &mut Timers,
    stop: &watch::Receiver<bool>,
) {
    let Invocation { event, mut reply } = call;
    let task = answer(setup, event, timers, stop);
    let result = tokio::select! {biased;()=reply.closed()=>return,result=task=>result};
    if let Err(_abandoned) = reply.send(result) {
        tracing::debug!("Tool invocation abandoned");
    }
}
async fn answer(
    setup: &mut Setup,
    event: Event,
    timers: &mut Timers,
    stop: &watch::Receiver<bool>,
) -> Response {
    let request = Request::Update {
        state: setup.state.clone(),
        event,
    };
    let reply = contracts::request(&mut setup.feature, request)
        .await
        .map_err(|error| error.to_string())?;
    let Reply::Updated { state, mut effects } = reply else {
        let reason = "Expected tool update".into();
        return Err(reason);
    };
    let Some(Effect::Respond(response)) = effects.pop() else {
        let reason = "Tool update must end with one Respond or Reject".into();
        return Err(reason);
    };
    let changes = stage(setup, None, effects, timers, stop)
        .await
        .map_err(|error| error.to_string())?;
    if *stop.borrow() {
        let reason = "Tool registration closed".into();
        return Err(reason);
    }
    commit(setup, state, timers, changes);
    response
}
fn expired(turn: Option<&Turn>) -> bool {
    turn.is_some_and(|generation| !matches!(generation.has_changed(), Ok(false)))
}

async fn update(
    setup: &mut Setup,
    input: Delivery,
    timers: &mut Timers,
    stop: &watch::Receiver<bool>,
) -> Result<(), Error> {
    let Delivery { event, turn } = input;
    let timer = matches!(event, Event::Elapsed(_));
    let request = Request::Update {
        state: setup.state.clone(),
        event,
    };
    let reply = contracts::request(&mut setup.feature, request).await?;
    let Reply::Updated { state, effects } = reply else {
        let reason = String::from("Expected a listener update");
        let error = Error::Diagnostic(reason);
        return Err(error);
    };
    let owner = turn.as_ref();
    let expiry = if timer { owner } else { None };
    if !*stop.borrow() && !expired(expiry) {
        let changes = stage(setup, owner, effects, timers, stop).await?;
        let lease = expiry.map(Turn::borrow);
        if !lease.as_ref().is_some_and(watch::Ref::has_changed) {
            commit(setup, state, timers, changes);
        }
    }
    Ok(())
}

async fn stage(
    setup: &Setup,
    turn: Option<&Turn>,
    effects: Vec<Effect>,
    timers: &Timers,
    stop: &watch::Receiver<bool>,
) -> Result<Changes, Error> {
    let mut facts = setup.facts.borrow().clone();
    let mut pending = Timers::new();
    for effect in effects {
        let scope = host::scope(&setup.caller, &permit, stop);
        let operation = (turn.cloned(), effect);
        match host::dispatch(&scope, operation, execute).await {
            Ok(change) => apply(change, &mut pending, &mut facts),
            Err(error) => {
                let Error::Denied(key) = error else {
                    return Err(error);
                };
                pending.insert(key, Pending::Denied);
            }
        }
    }
    let added = pending
        .keys()
        .filter(|key| !timers.contains_key(*key))
        .count();
    if timers.len() + added > CAPACITY {
        let reason = String::from("Listener timer capacity exceeded");
        let error = Error::Effect(reason);
        return Err(error);
    }
    Ok(Changes { facts, pending })
}

fn commit(setup: &mut Setup, state: String, timers: &mut Timers, changes: Changes) {
    let Changes { facts, mut pending } = changes;
    timers.append(&mut pending);
    setup.facts.send_if_modified(|previous| {
        if *previous == facts {
            return false;
        }
        *previous = facts;
        true
    });
    setup.state = state;
}

async fn permit(_: &domain::ExtensionId, request: &Action) -> Result<(), Error> {
    if matches!(request.1, Effect::Respond(_)) {
        let reason = "A reply requires a pending tool invocation".into();
        let error = Error::Effect(reason);
        return Err(error);
    }
    if let (
        None,
        Effect::Timer {
            key,
            scope: Scope::Turn,
            ..
        },
    ) = request
    {
        let name = key.clone();
        let error = Error::Denied(name);
        Err(error)
    } else {
        Ok(())
    }
}

async fn execute<P>(_: &host::Scope<'_, P>, operation: Action) -> Result<Action, Error>
where
    P: Sync,
{
    Ok(operation)
}

fn apply((turn, effect): Action, timers: &mut Timers, facts: &mut CustomFacts) {
    match effect {
        Effect::Respond(_) => tracing::error!("Unexpected tool response"),
        Effect::Timer {
            key,
            milliseconds,
            scope,
        } => {
            let delay = Duration::from_millis(milliseconds);
            let invocation = time::sleep(delay);
            let invocation = Box::pin(invocation);
            let owner = match scope {
                Scope::Session => None,
                Scope::Turn => turn,
            };
            let timer = Pending::Timer(invocation, owner);
            timers.insert(key, timer);
        }
        Effect::Publish { name, value } => {
            facts.insert(name, value);
        }
        Effect::Withdraw(name) => {
            facts.remove(&name);
        }
    }
}
