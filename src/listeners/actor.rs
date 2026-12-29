use super::service;
use crate::{exchange::Notice, peers, steering};
use futures_util::future::BoxFuture;
use pank_gleam::contracts::listener::State;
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
use std::{collections::BTreeMap, future, time::Duration};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time,
};

pub const CAPACITY: usize = 64;

#[derive(Clone)]
pub struct Session {
    pub id: String,
    pub main: bool,
    pub notices: mpsc::UnboundedSender<Notice>,
    pub steering: steering::Steering,
    pub turn: watch::Receiver<u64>,
}
pub struct Setup {
    pub active: Option<Turn>,
    pub caller: domain::ExtensionId,
    pub errors: mpsc::Sender<String>,
    pub facts: watch::Sender<CustomFacts>,
    pub feature: contracts::Feature<Request, Reply>,
    pub mailbox: Option<service::Mailbox>,
    pub service: Option<service::Service>,
    pub session: Session,
    pub state: State,
    pub submitted: std::collections::BTreeSet<String>,
    pub subscriptions: Vec<Subscription>,
}

type Response = Result<serde_json::Value, String>;
struct Invocation {
    event: Event,
    reply: oneshot::Sender<Response>,
}
#[derive(Clone)]
pub struct Endpoint(mpsc::Sender<Invocation>, Option<service::Service>);

pub struct Actor {
    endpoint: Endpoint,
    events: mpsc::Sender<Lifecycle>,
    mailbox: Option<(String, crate::endpoint::Lease)>,
    stop: watch::Sender<bool>,
}

pub type Turn = watch::Receiver<()>;

#[derive(Clone)]
pub enum Lifecycle {
    Accepted,
    Attached(Option<Turn>),
    AttemptFinished(Outcome),
    Closing,

    Finished(Outcome),
    Opened(StartReason),
    PromptClosed(PromptKind),
    PromptOpened(PromptKind),
    Settled(TurnOrigin, Outcome),
    Started(TurnOrigin, Turn),
    Submitted(String),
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

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Fetch(String),
    Timer(String),
}
struct Pending {
    turn: Option<Turn>,
    work: BoxFuture<'static, Event>,
}
type Action = (Option<Turn>, Effect);
type PendingWork = BTreeMap<Key, Pending>;

pub struct Prepared {
    setup: Setup,
    worklist: PendingWork,
}

enum Message {
    Cards(Option<String>, Vec<pank_gleam::contracts::listener::Badge>),
    Feedback(String),
    Steer(String),
    Submit(String),
}
struct Changes {
    cancelled: Vec<Key>,
    facts: CustomFacts,
    messages: Vec<Message>,
    pending: PendingWork,
}

pub fn mailbox(actor: &Actor) -> Option<&str> {
    actor.mailbox.as_ref().map(|(dir, _)| dir.as_str())
}

pub fn endpoint(actor: &Actor) -> Endpoint {
    actor.endpoint.clone()
}
pub async fn available(endpoint: &Endpoint) -> Result<bool, String> {
    let configured = endpoint.1.as_ref();
    if configured.is_none() {
        return Ok(true);
    }
    service::available(configured).await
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
        Lifecycle::Submitted(body) => (Event::Submitted(body), None),
        Lifecycle::Accepted => (Event::Accepted, None),
        Lifecycle::Closing => (Event::Closing, None),
    };
    Delivery { event, turn }
}

pub async fn prepare(mut setup: Setup, initial: Lifecycle) -> Result<Prepared, Error> {
    let mut worklist = PendingWork::new();
    let active = matches!(initial, Lifecycle::Attached(Some(_)));
    let input = delivery(initial);
    setup.active = input.turn.clone();
    if subscribed(&setup.subscriptions, &input.event) {
        let (_owner, stop) = watch::channel(false);
        update(&mut setup, input, &mut worklist, &stop).await?;
    }
    for sub in setup.subscriptions.clone() {
        if let Subscription::Mailbox(directory) = sub {
            let status = if active {
                peers::Status::Busy
            } else {
                peers::Status::Idle
            };
            let id = setup.session.id.clone();
            let agent = crate::endpoint::identity(id, status).map_err(|error| {
                let reason = error.to_string();
                Error::Effect(reason)
            })?;
            let data = serde_json::json!(agent);
            let identity = Delivery {
                event: Event::Identity(data),
                turn: None,
            };
            let (_owner, stop) = watch::channel(false);
            update(&mut setup, identity, &mut worklist, &stop).await?;
            setup.mailbox = Some(service::Mailbox { agent, directory });
        }
    }
    Ok(Prepared { setup, worklist })
}

pub async fn start(
    prepared: Prepared,
    backlog: &[Lifecycle],
    mut previous: Option<&mut Actor>,
) -> Result<Actor, String> {
    let (events, inbox) = mpsc::channel(CAPACITY);
    let (stop, cancellation) = watch::channel(false);
    let (sender, calls) = mpsc::channel(CAPACITY);
    let required = if prepared
        .setup
        .subscriptions
        .contains(&Subscription::NeedsService)
    {
        prepared.setup.service.clone()
    } else {
        None
    };
    let endpoint = Endpoint(sender, required);
    let mut actor = Actor {
        mailbox: None,
        endpoint,
        events,
        stop,
    };
    let (target, mail) = mpsc::channel(CAPACITY);
    if let Some(mailbox) = &prepared.setup.mailbox {
        let directory = mailbox.directory.clone();
        let agent = mailbox.agent.clone();

        let current = previous
            .as_deref_mut()
            .and_then(|old_actor| old_actor.mailbox.as_mut())
            .filter(|(dir, _)| *dir == directory);
        let listener = if let Some((_, listener)) = current {
            crate::endpoint::transfer(listener, target, agent);
            let old = previous;
            old.and_then(|old_actor| old_actor.mailbox.take())
                .ok_or("Mailbox retired")?
                .1
        } else {
            let dir = directory.clone();
            let listener = crate::endpoint::listen(agent, target, dir)
                .await
                .map_err(|error| error.to_string())?;
            crate::endpoint::lease(listener)
        };
        actor.mailbox = Some((directory, listener));
    }
    for event in backlog {
        let pending = event.clone();
        send(&actor, pending)?;
    }
    let task = listen(prepared, inbox, calls, cancellation, mail);
    tokio::spawn(task);
    Ok(actor)
}

pub fn send(actor: &Actor, event: Lifecycle) -> Result<(), String> {
    if matches!(event, Lifecycle::Closing) {
        return actor.stop.send(true).map_err(|error| error.to_string());
    }
    if let Some((_, endpoint)) = &actor.mailbox {
        if matches!(event, Lifecycle::Started(..)) {
            crate::endpoint::report(endpoint, peers::Status::Busy);
        }
        if matches!(event, Lifecycle::Finished(_)) {
            crate::endpoint::report(endpoint, peers::Status::Idle);
        }
    }
    actor
        .events
        .try_send(event)
        .map_err(|error| format!("Listener queue: {error}"))
}

async fn completion(worklist: &mut PendingWork) -> Delivery {
    future::poll_fn(|cx| {
        let mut result = None;
        worklist.retain(|_, pending| {
            if result.is_none()
                && let std::task::Poll::Ready(event) = pending.work.as_mut().poll(cx)
            {
                result = Some(Delivery {
                    event,
                    turn: pending.turn.take(),
                });
                return false;
            }
            true
        });
        result.map_or(std::task::Poll::Pending, std::task::Poll::Ready)
    })
    .await
}
async fn next(
    inbox: &mut mpsc::Receiver<Lifecycle>,
    stop: &mut watch::Receiver<bool>,
    worklist: &mut PendingWork,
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
        reply = completion(worklist) => return Some(reply),
    };
    if matches!(
        event,
        Lifecycle::Opened(_)
            | Lifecycle::Started(_, _)
            | Lifecycle::Finished(_)
            | Lifecycle::Closing
    ) {
        worklist.retain(|_, pending| pending.turn.is_none());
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

        Event::ToolSettled { .. } => subscriptions.contains(&Subscription::ToolOutcomes),

        Event::Submitted(_) | Event::Accepted => subscriptions
            .iter()
            .any(|sub| matches!(sub, Subscription::Mailbox(_))),
        Event::Elapsed(_)
        | Event::Denied(_)
        | Event::Fetched { .. }
        | Event::Inbox(_)
        | Event::Identity(_) => true,
        Event::Invoke { .. } | Event::PeerError(_) | Event::Queued(_) | Event::Peers(_) => false,
    }
}

async fn listen(
    prepared: Prepared,
    inbox: mpsc::Receiver<Lifecycle>,
    calls: mpsc::Receiver<Invocation>,
    mut stop: watch::Receiver<bool>,
    mail: mpsc::Receiver<serde_json::Value>,
) {
    let cancellation = stop.clone();
    let task = process(prepared, inbox, calls, cancellation, mail);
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
    mut mail: mpsc::Receiver<serde_json::Value>,
) {
    let Prepared {
        mut setup,
        mut worklist,
    } = prepared;
    loop {
        let input = tokio::select! {
            biased;
            event = next(&mut inbox, &mut stop, &mut worklist) => {
                let Some(input) = event else { break; };
                input
            },
            Some(data) = mail.recv() => Delivery { event: Event::Inbox(data), turn: None },
            Some(call) = calls.recv() => {
                respond(&mut setup, call, &mut worklist, &stop).await;
                continue;
            }
        };
        if matches!(input.event, Event::TurnStarted(_) | Event::TurnFinished(_)) {
            setup.active = input.turn.clone();
        }
        if let Event::Submitted(body) = &input.event
            && !setup.submitted.remove(body)
        {
            continue;
        }
        let owner = input.turn.as_ref();
        if matches!(input.event, Event::Elapsed(_)) && expired(owner) {
            continue;
        }
        let closing = matches!(input.event, Event::Closing);
        if subscribed(&setup.subscriptions, &input.event)
            && let Err(error) = update(&mut setup, input, &mut worklist, &stop).await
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
    worklist: &mut PendingWork,
    stop: &watch::Receiver<bool>,
) {
    let Invocation { event, mut reply } = call;
    let task = answer(setup, event, worklist, stop);
    let result = tokio::select! {biased;()=reply.closed()=>return,result=task=>result};
    if let Err(_abandoned) = reply.send(result) {
        tracing::debug!("Tool invocation abandoned");
    }
}
async fn answer(
    setup: &mut Setup,
    event: Event,
    worklist: &mut PendingWork,
    stop: &watch::Receiver<bool>,
) -> Response {
    let mut input = event;
    let mut staged = setup.state.clone();
    let mut exchanged = false;
    loop {
        let request = Request::Update {
            state: staged,
            event: input,
        };
        let reply = contracts::request(&mut setup.feature, request)
            .await
            .map_err(|error| error.to_string())?;
        let Reply::Updated { state, mut effects } = reply else {
            let reason = "Expected tool update".into();
            return Err(reason);
        };
        if effects.len() == 1
            && matches!(
                effects.first(),
                Some(Effect::Exchange(_) | Effect::ListPeers | Effect::Send { .. })
            )
        {
            if exchanged {
                let reason = "Tool exceeded one exchange".into();
                return Err(reason);
            }
            exchanged = true;
            staged = state;
            let operation = effects.pop().ok_or("Missing tool operation")?;
            let mailbox_ready = setup.mailbox.is_some();
            let service_ready = setup.service.is_some();
            let authorize = async move |_: &domain::ExtensionId, action: &Effect| {
                let allowed = if matches!(action, Effect::Exchange(_)) {
                    service_ready
                } else {
                    mailbox_ready
                };
                if !allowed {
                    let reason = "No registered service or mailbox".into();
                    let error = Error::Denied(reason);
                    return Err(error);
                }
                Ok(())
            };
            let scope = host::scope(&setup.caller, &authorize, stop);
            let mailbox = setup.mailbox.clone();
            let service = setup.service.clone();
            input = host::dispatch(&scope, operation, async move |_, effect| {
                if let Effect::Exchange(query) = effect {
                    let key = String::new();
                    let reply_event = service::fetch(service, key, query).await;
                    Ok(reply_event)
                } else {
                    let owner = mailbox.ok_or_else(|| {
                        let reason = "No registered mailbox".into();
                        Error::Denied(reason)
                    })?;
                    let completion = service::exchange(owner, effect).await;
                    Ok(completion)
                }
            })
            .await
            .map_err(|error| error.to_string())?;
            continue;
        }
        let Some(Effect::Respond(response)) = effects.pop() else {
            let reason = "Tool update must end with one Respond or Reject".into();
            return Err(reason);
        };
        let keys = worklist.keys().cloned().collect();
        let changes = stage(setup, None, effects, keys, stop)
            .await
            .map_err(|error| error.to_string())?;
        if *stop.borrow() {
            let reason = "Tool registration closed".into();
            return Err(reason);
        }
        commit(setup, state, worklist, changes);
        return response;
    }
}

fn expired(turn: Option<&Turn>) -> bool {
    turn.is_some_and(|generation| !matches!(generation.has_changed(), Ok(false)))
}

async fn update(
    setup: &mut Setup,
    input: Delivery,
    worklist: &mut PendingWork,
    stop: &watch::Receiver<bool>,
) -> Result<(), Error> {
    let Delivery { event, turn } = input;
    let initial = matches!(
        event,
        Event::Opened(_) | Event::Attached(_) | Event::Identity(_)
    );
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
        let keys = worklist.keys().cloned().collect();
        let changes = stage(setup, owner, effects, keys, stop).await?;
        if initial && !changes.messages.is_empty() {
            let reason = "Session messages require an active listener".into();
            let error = Error::Effect(reason);
            return Err(error);
        }
        let lease = expiry.map(Turn::borrow);
        if !lease.as_ref().is_some_and(watch::Ref::has_changed) {
            commit(setup, state, worklist, changes);
        }
    }
    Ok(())
}

async fn stage(
    setup: &Setup,
    turn: Option<&Turn>,
    effects: Vec<Effect>,
    worklist: Vec<Key>,
    stop: &watch::Receiver<bool>,
) -> Result<Changes, Error> {
    let mut facts = setup.facts.borrow().clone();
    let mut pending = PendingWork::new();
    let mut cancelled = Vec::new();
    let mut messages = Vec::new();
    for action in effects {
        let main = setup.session.main;
        let authorize =
            async move |_: &domain::ExtensionId, operation: &Action| permit(main, operation);
        let scope = host::scope(&setup.caller, &authorize, stop);
        let operation = (turn.cloned(), action);
        match host::dispatch(&scope, operation, execute).await {
            Ok((_, Effect::CancelTimer(key))) => {
                let identifier = Key::Timer(key);
                pending.remove(&identifier);
                cancelled.push(identifier);
            }
            Ok((_, Effect::CancelFetch(key))) => {
                let identifier = Key::Fetch(key);
                pending.remove(&identifier);
                cancelled.push(identifier);
            }
            Ok((_, Effect::Submit(body))) => {
                let message = Message::Submit(body);
                messages.push(message);
            }
            Ok((_, Effect::Display(rows))) => {
                let cards = Message::Cards(None, rows);
                messages.push(cards);
            }
            Ok((_, Effect::SubmitWith(body, rows))) => {
                let content = Some(body);
                let cards = Message::Cards(content, rows);
                messages.push(cards);
            }
            Ok((_, Effect::Notice(body))) => {
                let message = Message::Feedback(body);
                messages.push(message);
            }
            Ok((_, Effect::Steer(body))) => {
                let message = Message::Steer(body);
                messages.push(message);
            }
            Ok((_, Effect::Fetch { key, request })) => {
                let service = setup.service.clone();
                let label = key.clone();
                let work = service::fetch(service, label, request);
                let item = Pending {
                    work: Box::pin(work),
                    turn: None,
                };
                let identifier = Key::Fetch(key);
                pending.insert(identifier, item);
            }
            Ok(change) => apply(change, &mut pending, &mut facts)?,
            Err(error) => {
                let Error::Denied(key) = error else {
                    return Err(error);
                };
                let label = key.clone();
                let work = Box::pin(async move { Event::Denied(label) });
                let identifier = Key::Timer(key);
                pending.insert(identifier, Pending { work, turn: None });
            }
        }
    }
    let retained = worklist
        .iter()
        .filter(|key| !cancelled.contains(key) && !pending.contains_key(*key))
        .count();
    if retained + pending.len() > CAPACITY {
        let reason = String::from("Listener pending effect capacity exceeded");
        let error = Error::Effect(reason);
        return Err(error);
    }
    Ok(Changes {
        cancelled,
        facts,
        messages,
        pending,
    })
}

fn remember(setup: &mut Setup, body: &str) {
    if setup.mailbox.is_some() {
        let text = body.to_owned();
        setup.submitted.insert(text);
    }
}
fn commit(setup: &mut Setup, state: State, worklist: &mut PendingWork, changes: Changes) {
    let Changes {
        facts,
        mut pending,
        cancelled,
        messages,
    } = changes;
    for key in cancelled {
        worklist.remove(&key);
    }
    for effect in messages {
        let notice = match effect {
            Message::Submit(body) => {
                remember(setup, &body);
                Notice::Submit(body)
            }
            Message::Cards(body, rows) => {
                if let Some(text) = &body {
                    remember(setup, text);
                }
                Notice::Cards(body, rows)
            }
            Message::Feedback(body) => Notice::Feedback(body),
            Message::Steer(body) => {
                if let Some(active) = &setup.active {
                    let number = *setup.session.turn.borrow();
                    if matches!(active.has_changed(), Ok(false)) {
                        remember(setup, &body);
                        steering::push_to_turn(&setup.session.steering, number, body);
                    }
                }
                continue;
            }
        };
        if let Err(error) = setup.session.notices.send(notice) {
            tracing::error!(%error);
        }
    }
    worklist.append(&mut pending);
    setup.facts.send_if_modified(|previous| {
        if *previous == facts {
            return false;
        }
        *previous = facts;
        true
    });
    setup.state = state;
}

fn permit(main: bool, request: &Action) -> Result<(), Error> {
    if !main
        && matches!(
            request.1,
            Effect::Submit(_)
                | Effect::Display(_)
                | Effect::SubmitWith(..)
                | Effect::Notice(_)
                | Effect::Steer(_)
        )
    {
        let reason = "Main session required".into();
        let error = Error::Effect(reason);
        return Err(error);
    }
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

fn apply(
    (turn, effect): Action,
    worklist: &mut PendingWork,
    facts: &mut CustomFacts,
) -> Result<(), Error> {
    match effect {
        Effect::Timer {
            key,
            milliseconds,
            scope,
        } => {
            let delay = Duration::from_millis(milliseconds);
            let invocation = time::sleep(delay);

            let owner = match scope {
                Scope::Session => None,
                Scope::Turn => turn,
            };
            let label = key.clone();
            let work = Box::pin(async move {
                invocation.await;
                Event::Elapsed(label)
            });
            let timer = Pending { work, turn: owner };
            let identifier = Key::Timer(key);
            worklist.insert(identifier, timer);
        }
        Effect::Publish { name, value } => {
            facts.insert(name, value);
        }
        Effect::Withdraw(name) => {
            facts.remove(&name);
        }
        Effect::Exchange(_)
        | Effect::ListPeers
        | Effect::Send { .. }
        | Effect::Respond(_)
        | Effect::Fetch { .. }
        | Effect::CancelFetch(_)
        | Effect::CancelTimer(_)
        | Effect::Display(_)
        | Effect::SubmitWith(..)
        | Effect::Submit(_)
        | Effect::Steer(_)
        | Effect::Notice(_) => {
            let reason = "Expected a tool invocation".into();
            let error = Error::Effect(reason);
            return Err(error);
        }
    }
    Ok(())
}
