use pank_gleam::contracts::sources::Facts as CustomFacts;
use pank_gleam::{
    Error,
    contracts::{
        self,
        listener::{Effect, Event, Reply, Request, Scope, Subscription},
    },
    domain, host,
};
use std::{collections::BTreeMap, future, time::Duration};
use tokio::{
    sync::{mpsc, watch},
    time::{self, Instant},
};

const CAPACITY: usize = 64;

pub struct Setup {
    pub caller: domain::ExtensionId,
    pub errors: mpsc::Sender<String>,
    pub facts: watch::Sender<CustomFacts>,
    pub feature: contracts::Feature<Request, Reply>,
    pub state: String,
    pub subscriptions: Vec<Subscription>,
}

pub struct Actor {
    events: mpsc::Sender<Event>,
    stop: watch::Sender<bool>,
}

enum Pending {
    Denied,
    Timer(Instant, Scope),
}

type Action = (bool, Effect);
type Timers = BTreeMap<String, Pending>;

pub struct Prepared {
    active: bool,
    setup: Setup,
    timers: Timers,
}

pub async fn prepare(mut setup: Setup, event: Event) -> Result<Prepared, Error> {
    let mut timers = Timers::new();
    let active = track(&event, &mut timers, false);
    if subscribed(&setup.subscriptions, &event) {
        let (_owner, stop) = watch::channel(false);
        update(&mut setup, event, active, &mut timers, &stop).await?;
    }
    Ok(Prepared {
        active,
        setup,
        timers,
    })
}

pub fn start(prepared: Prepared) -> Actor {
    let (events, inbox) = mpsc::channel(CAPACITY);
    let (stop, cancellation) = watch::channel(false);
    let task = listen(prepared, inbox, cancellation);
    tokio::spawn(task);
    Actor { events, stop }
}

pub fn send(actor: &Actor, event: Event) -> Result<(), String> {
    if *actor.stop.borrow() {
        let reason = String::from("Listener has closed");
        return Err(reason);
    }
    match event {
        Event::Elapsed(_) | Event::Denied(_) => {
            let reason = String::from("Listener replies are private");
            Err(reason)
        }
        Event::Closing => actor.stop.send(true).map_err(|error| error.to_string()),
        lifecycle @ (Event::Opened
        | Event::Attached(_)
        | Event::TurnStarted
        | Event::TurnFinished(_)) => actor.events.try_send(lifecycle).map_err(|error| {
            actor.stop.send_replace(false);
            format!("Listener queue: {error}")
        }),
    }
}

async fn completion(timers: &Timers) -> Event {
    let deadlines = timers.iter().map(|(key, pending)| {
        let deadline = match pending {
            Pending::Timer(at, _) => Some(*at),
            Pending::Denied => None,
        };
        (deadline, key)
    });
    match deadlines.min() {
        Some((Some(at), key)) => {
            time::sleep_until(at).await;
            let name = key.clone();
            Event::Elapsed(name)
        }
        Some((None, key)) => {
            let name = key.clone();
            Event::Denied(name)
        }
        None => future::pending().await,
    }
}

async fn next(
    inbox: &mut mpsc::Receiver<Event>,
    stop: &mut watch::Receiver<bool>,
    timers: &mut Timers,
) -> Option<Event> {
    tokio::select! {
        biased;
        _ = stop.changed() => {
            if !*stop.borrow() {
                return None;
            }
            inbox.close();
            Some(inbox.recv().await.unwrap_or(Event::Closing))
        }
        event = inbox.recv() => event.or_else(|| (*stop.borrow()).then_some(Event::Closing)),
        reply = completion(timers) => {
            if let Event::Elapsed(key) | Event::Denied(key) = &reply {
                timers.remove(key);
            }
            Some(reply)
        }
    }
}

fn subscribed(subscriptions: &[Subscription], event: &Event) -> bool {
    match event {
        Event::Opened | Event::Attached(_) | Event::Closing => subscriptions
            .iter()
            .any(|item| matches!(item, Subscription::Sessions)),
        Event::TurnStarted | Event::TurnFinished(_) => subscriptions
            .iter()
            .any(|item| matches!(item, Subscription::Turns)),
        Event::Elapsed(_) | Event::Denied(_) => true,
    }
}

fn track(event: &Event, timers: &mut Timers, active: bool) -> bool {
    let started = match event {
        Event::Attached(active_turn) => *active_turn,
        Event::TurnStarted => true,
        Event::TurnFinished(_) | Event::Opened | Event::Closing => false,
        Event::Elapsed(_) | Event::Denied(_) => return active,
    };
    timers.retain(|_, pending| !matches!(pending, Pending::Timer(_, Scope::Turn)));
    started
}

async fn listen(prepared: Prepared, inbox: mpsc::Receiver<Event>, mut stop: watch::Receiver<bool>) {
    let cancellation = stop.clone();
    let task = process(prepared, inbox, cancellation);
    tokio::select! {
        biased;
        Err(_) = stop.wait_for(|closing| *closing) => (),
        () = task => (),
    }
}

async fn process(
    prepared: Prepared,
    mut inbox: mpsc::Receiver<Event>,
    mut stop: watch::Receiver<bool>,
) {
    let Prepared {
        mut setup,
        mut active,
        mut timers,
    } = prepared;
    while let Some(event) = next(&mut inbox, &mut stop, &mut timers).await {
        active = track(&event, &mut timers, active);
        let closing = matches!(event, Event::Closing);
        if subscribed(&setup.subscriptions, &event)
            && let Err(error) = update(&mut setup, event, active, &mut timers, &stop).await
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

async fn update(
    setup: &mut Setup,
    event: Event,
    active: bool,
    timers: &mut Timers,
    stop: &watch::Receiver<bool>,
) -> Result<(), Error> {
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
    if !*stop.borrow() && !effects.is_empty() {
        let mut facts = setup.facts.borrow().clone();
        let mut pending = Timers::new();
        for effect in effects {
            let scope = host::scope(&setup.caller, &permit, stop);
            let operation = (active, effect);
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
        timers.append(&mut pending);
        setup.facts.send_if_modified(|previous| {
            if *previous == facts {
                return false;
            }
            *previous = facts;
            true
        });
    }
    setup.state = state;
    Ok(())
}

async fn permit(_: &domain::ExtensionId, request: &Action) -> Result<(), Error> {
    if let (
        false,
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
async fn execute<P>(_: &host::Scope<'_, P>, (_, effect): Action) -> Result<Effect, Error>
where
    P: Sync,
{
    Ok(effect)
}
fn apply(effect: Effect, timers: &mut Timers, facts: &mut CustomFacts) {
    match effect {
        Effect::Timer {
            key,
            milliseconds,
            scope,
        } => {
            let delay = Duration::from_millis(milliseconds);
            let at = Instant::now() + delay;
            let timer = Pending::Timer(at, scope);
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
