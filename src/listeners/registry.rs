use super::actor::{self, Lifecycle};
use super::debug;

use crate::{config, local_text, watch};
use futures_util::{StreamExt as _, future::BoxFuture, stream::FuturesUnordered};
use pank_gleam::contracts::sources::Facts as CustomFacts;
use pank_gleam::{
    self as gleam,
    contracts::{
        self,
        listener::{
            LISTENER, Outcome, PromptKind, Reply, Request, StartReason, Subscription, TurnOrigin,
            WorkerState,
        },
    },
    domain,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
};
use tokio::sync::{mpsc, watch as channel};

const BUNDLED: [(&str, &str); 5] = [
    (
        "goal",
        include_str!("../../extensions/src/listeners/goal.gleam"),
    ),
    (
        "messenger",
        include_str!("../../extensions/src/listeners/messenger.gleam"),
    ),
    (
        "woodpecker",
        include_str!("../../extensions/src/listeners/woodpecker.gleam"),
    ),
    (
        "exa",
        include_str!("../../extensions/src/listeners/exa.gleam"),
    ),
    (
        "lifecycle",
        include_str!("../../extensions/src/listeners/lifecycle.gleam"),
    ),
];

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error(transparent)]
    Compile(#[from] gleam::Error),
    #[error(transparent)]
    Identifier(#[from] domain::Error),
    #[error(transparent)]
    Read(#[from] io::Error),
    #[error("Expected listener registration")]
    Registration,
    #[error("Service: {0}")]
    Service(String),
}

#[derive(Clone)]
pub struct Factory {
    destination: Option<Session>,
    directory: PathBuf,
    session: gleam::Session,
}

#[derive(Clone)]
pub struct Link {
    boundary: channel::Sender<()>,
    catalog: channel::Receiver<Option<Catalog>>,
    events: mpsc::Sender<Lifecycle>,
    reserved: channel::Sender<Option<BTreeSet<String>>>,
    view: View,
}

#[derive(Clone, Default)]
pub struct View(Option<(channel::Receiver<Snapshot>, debug::Selection)>);

#[derive(Clone, Default, PartialEq)]
struct Snapshot {
    errors: Vec<String>,
    mailboxes: BTreeMap<String, String>,
    scenarios: debug::Catalog,
    values: CustomFacts,
}

#[derive(Clone)]
enum Source {
    Bundled(&'static str),
    File(PathBuf),
}

#[derive(Clone)]
pub enum Signal {
    Accepted,
    Attempt(Outcome),
    Close,
    Finish(Outcome),
    Open(StartReason),
    PromptClosed(PromptKind),
    PromptOpened(PromptKind),
    Settled(TurnOrigin, Outcome),
    Start(TurnOrigin),
    Submitted(String),
    ToolSettled {
        call: String,
        name: String,
        outcome: Outcome,
    },
    Worker {
        active: u32,
        id: String,
        role: String,
        state: WorkerState,
    },
}

pub type Endpoint = actor::Endpoint;

pub type Session = actor::Session;

type Definitions = BTreeMap<String, serde_json::Value>;
type Catalog = Vec<(String, serde_json::Value, Endpoint)>;
struct Active {
    actor: actor::Actor,
    errors: mpsc::Receiver<String>,
    facts: channel::Receiver<CustomFacts>,
    scenarios: debug::Scenarios,
    tools: Definitions,
}

#[derive(Default)]
struct Registry {
    entries: BTreeMap<String, Active>,
    failures: BTreeMap<String, String>,
    sources: BTreeMap<String, String>,
    turn: Option<actor::Turn>,
}

struct Candidate {
    errors: mpsc::Receiver<String>,
    facts: channel::Receiver<CustomFacts>,
    prepared: actor::Prepared,
    scenarios: debug::Scenarios,
    source: String,
    tools: Definitions,
}

enum Change {
    Discovered(io::Result<BTreeMap<String, PathBuf>>),
    Prepared(String, Box<Result<Option<Candidate>, Error>>),
}

type Pending = FuturesUnordered<BoxFuture<'static, Change>>;

pub fn tool(view: &View, raw: &str) -> Result<debug::Feedback, String> {
    let available = scenarios(view);
    debug::tool(available, raw)
}

pub fn publish_diagnostics(view: &View, report: String) {
    if let Some((_, selection)) = &view.0 {
        debug::publish_diagnostics(selection, report);
    }
}

pub fn diagnostics(view: &View) -> Option<String> {
    let (_, selection) = view.0.as_ref()?;
    debug::diagnostics(selection)
}

pub fn surfaces(view: &View, names: debug::Surfaces) -> Option<String> {
    let (_, selection) = view.0.as_ref()?;
    debug::surfaces(selection, names)
}

pub fn drain(view: &View) -> Vec<debug::Event> {
    match &view.0 {
        Some((_, selection)) => debug::drain(selection),
        None => Vec::new(),
    }
}

fn scenarios(view: &View) -> debug::View<'_> {
    let (current, selection) = view.0.as_ref()?;
    let catalog = current.borrow().scenarios.clone();
    Some((catalog, selection))
}

pub fn reserve(link: &Link, names: BTreeSet<String>) {
    let reserved = Some(names);
    link.reserved.send_if_modified(|current| {
        if *current == reserved {
            return false;
        }
        *current = reserved;
        true
    });
}
pub fn review_key(endpoint: &Endpoint) -> Option<&str> {
    actor::review_key(endpoint)
}

pub async fn tools(link: &Link) -> Result<Catalog, String> {
    let mut current = link.catalog.clone();
    let catalog = current
        .wait_for(Option::is_some)
        .await
        .map_err(|error| error.to_string())?
        .clone()
        .ok_or_else(|| String::from("Listener registry closed"))?;

    let mut offers = Catalog::new();
    for entry in catalog {
        if actor::available(&entry.2).await? {
            offers.push(entry);
        }
    }
    Ok(offers)
}
pub async fn invoke(
    endpoint: &Endpoint,
    event: pank_gleam::contracts::listener::Event,
) -> Result<serde_json::Value, String> {
    actor::invoke(endpoint, event).await
}
pub fn factory(directory: &Path, session: &gleam::Session) -> Factory {
    Factory {
        directory: directory.to_owned(),
        session: session.clone(),
        destination: None,
    }
}

pub fn connect(factory: &Factory, destination: Session) -> Link {
    let (events, incoming) = mpsc::channel(128);
    let initial = Snapshot::default();
    let (updates, receiver) = channel::channel(initial);
    let mut runtime = factory.clone();
    runtime.destination = Some(destination);
    let (offers, catalog) = channel::channel(None);
    let (reserved, names) = channel::channel(None);
    let task = follow(runtime, incoming, updates, offers, names);
    tokio::spawn(task);
    let selection = debug::selection();
    let current = Some((receiver, selection));
    let view = View(current);
    Link {
        events,
        catalog,
        reserved,
        view,
        boundary: channel::Sender::new(()),
    }
}

pub fn view(link: Option<&Link>) -> View {
    match link {
        Some(value) => value.view.clone(),
        None => View::default(),
    }
}

pub fn report(
    view: &View,
    owner: &str,
) -> (Option<String>, Option<pank_gleam::contracts::sources::Fact>) {
    let Some((current, _)) = &view.0 else {
        return (None, None);
    };
    let snapshot = current.borrow();
    let directory = snapshot.mailboxes.get(owner).cloned();
    let key = format!("{owner}.status");
    let value = snapshot.values.get(&key).cloned();
    drop(snapshot);
    (directory, value)
}

pub fn values(view: &View) -> CustomFacts {
    match &view.0 {
        Some((current, selection)) => {
            let snapshot = current.borrow();
            debug::values(selection, &snapshot.scenarios, &snapshot.values)
        }
        None => CustomFacts::new(),
    }
}

pub fn errors(view: &View) -> Vec<String> {
    match &view.0 {
        Some((current, _)) => current.borrow().errors.clone(),
        None => Vec::new(),
    }
}

pub async fn changed(view: &mut View) {
    if let Some((current, selection)) = &mut view.0 {
        let result = tokio::select! {
            result = current.changed() => result,
            () = debug::changed(selection) => return,
        };
        match result {
            Ok(()) => return,
            Err(error) => tracing::trace!(%error),
        }
    }
    std::future::pending::<()>().await;
}

pub fn emit(link: &Link, signal: Signal) {
    let boundary = matches!(
        signal,
        Signal::Open(_) | Signal::Close | Signal::Start(_) | Signal::Finish(_)
    );
    if boundary {
        link.boundary.send_replace(());
    }
    let event = match signal {
        Signal::ToolSettled {
            call,
            name,
            outcome,
        } => Lifecycle::ToolSettled {
            call,
            name,
            outcome,
        },
        Signal::Open(reason) => Lifecycle::Opened(reason),
        Signal::Submitted(text) => Lifecycle::Submitted(text),
        Signal::Accepted => Lifecycle::Accepted,
        Signal::Close => Lifecycle::Closing,
        Signal::Start(origin) => {
            let turn = link.boundary.subscribe();
            Lifecycle::Started(origin, turn)
        }
        Signal::Attempt(result) => Lifecycle::AttemptFinished(result),
        Signal::Finish(result) => Lifecycle::Finished(result),
        Signal::Settled(origin, result) => Lifecycle::Settled(origin, result),
        Signal::Worker {
            active,
            id,
            role,
            state,
        } => Lifecycle::WorkerTransition {
            active,
            id,
            role,
            state,
        },
        Signal::PromptOpened(kind) => Lifecycle::PromptOpened(kind),
        Signal::PromptClosed(kind) => Lifecycle::PromptClosed(kind),
    };
    if let Err(error) = link.events.try_send(event) {
        tracing::error!(%error, "Cannot deliver listener event");
    }
}

#[must_use]
pub fn eligible(subscriptions: &[Subscription], main: bool) -> bool {
    main || !subscriptions
        .iter()
        .any(|sub| matches!(sub, Subscription::Mailbox(_) | Subscription::PlanReview(_)))
}

async fn prepare(
    session: &mut gleam::Session,
    name: &str,
    source_input: Source,
    previous: Option<&String>,
    event: Lifecycle,
    destination: Session,
) -> Result<Option<Candidate>, Error> {
    let source = match source_input {
        Source::Bundled(code) => code.to_owned(),
        Source::File(path) => local_text::read(&path).await?,
    };
    if previous == Some(&source) {
        return Ok(None);
    }
    let identity = name.to_owned();
    let caller = domain::extension(identity)?;
    let mut feature = contracts::load(session, &LISTENER, &source).await?;
    let Reply::Registered {
        initial,
        scenarios,
        subscriptions,
    } = contracts::request(&mut feature, Request::Register).await?
    else {
        return Err(Error::Registration);
    };
    if subscriptions
        .iter()
        .filter(|item| matches!(item, Subscription::Mailbox(_)))
        .count()
        > 1
    {
        return Err(Error::Registration);
    }
    if !eligible(&subscriptions, destination.main) {
        return Ok(None);
    }
    let service = super::service::resolve(&caller).map_err(Error::Service)?;
    let available = service.is_some() || !subscriptions.contains(&Subscription::NeedsService);
    let (errors, reports) = mpsc::channel(1);
    let empty = CustomFacts::new();
    let (facts, values) = channel::channel(empty);
    let mut tools = Definitions::new();
    for subscription in &subscriptions {
        if let pank_gleam::contracts::listener::Subscription::Tool {
            name: tool,
            definition,
        } = subscription
        {
            let key = tool.clone();
            let schema = definition.clone();
            if tools.insert(key, schema).is_some() {
                return Err(Error::Registration);
            }
        }
    }
    if !available {
        tools.clear();
    }
    let setup = actor::Setup {
        active: None,
        submitted: BTreeSet::new(),
        session: destination,
        service,
        mailbox: None,
        caller,
        errors,
        facts,
        feature,
        state: initial,
        subscriptions,
    };
    let prepared = actor::prepare(setup, event).await?;
    let candidate = Candidate {
        scenarios: std::sync::Arc::new(scenarios),
        tools,
        errors: reports,
        facts: values,
        prepared,
        source,
    };
    let replacement = Some(candidate);
    Ok(replacement)
}

fn scan(factory: &Factory) -> Pending {
    let pending = Pending::new();
    let root = factory.directory.clone();
    let discovery = async move {
        let paths = config::listeners(&root).await;
        Change::Discovered(paths)
    };
    let task = Box::pin(discovery);
    pending.push(task);
    pending
}

fn schedule(
    registry: &mut Registry,
    paths: BTreeMap<String, PathBuf>,
    factory: &Factory,
    initial: &Lifecycle,
    pending: &Pending,
) {
    let mut sources: BTreeMap<String, Source> = BUNDLED
        .iter()
        .map(|(name, code)| ((*name).to_owned(), Source::Bundled(code)))
        .collect();
    for (name, path) in paths {
        let file = Source::File(path);
        sources.insert(name, file);
    }
    registry
        .entries
        .retain(|name, _| sources.contains_key(name));
    registry
        .sources
        .retain(|name, _| sources.contains_key(name));
    registry
        .failures
        .retain(|name, _| sources.contains_key(name));
    for (name, source_input) in sources {
        let mut runtime = factory.session.clone();
        let Some(destination) = factory.destination.clone() else {
            return;
        };
        let event = initial.clone();
        let previous = registry.sources.get(&name).cloned();
        let task = async move {
            let known = previous.as_ref();
            let result =
                prepare(&mut runtime, &name, source_input, known, event, destination).await;
            let change = Box::new(result);
            Change::Prepared(name, change)
        };
        let request = Box::pin(task);
        pending.push(request);
    }
}

async fn activate(
    registry: &mut Registry,
    name: String,
    result: Result<Option<Candidate>, Error>,
    backlog: &[Lifecycle],
    reserved: Option<&BTreeSet<String>>,
) {
    registry.failures.remove(&name);
    let candidate = match result {
        Ok(None) => return,
        Ok(Some(candidate)) => candidate,
        Err(error) => {
            let reason = error.to_string();
            registry.failures.insert(name, reason);
            return;
        }
    };
    for key in candidate.tools.keys() {
        if reserved.is_some_and(|names| names.contains(key))
            || registry
                .entries
                .iter()
                .any(|(owner, active)| owner != &name && active.tools.contains_key(key))
        {
            let reason = format!("Tool already registered: {key}");
            registry.failures.insert(name, reason);
            return;
        }
    }
    let owner = registry
        .entries
        .get_mut(&name)
        .map(|active| &mut active.actor);
    let actor = match actor::start(candidate.prepared, backlog, owner).await {
        Ok(actor) => actor,
        Err(reason) => {
            registry.failures.insert(name, reason);
            return;
        }
    };
    let active = Active {
        scenarios: candidate.scenarios,
        tools: candidate.tools,
        actor,
        errors: candidate.errors,
        facts: candidate.facts,
    };
    let id = name.clone();
    registry.sources.insert(id, candidate.source);
    registry.entries.insert(name, active);
}

fn publish(registry: &Registry, updates: &channel::Sender<Snapshot>) {
    let mut values = CustomFacts::new();
    let mut mailboxes = BTreeMap::new();
    for (owner, active) in &registry.entries {
        if let Some(directory) = actor::mailbox(&active.actor) {
            let name = owner.clone();
            let dir = directory.to_owned();
            mailboxes.insert(name, dir);
        }
        for (key, value) in active.facts.borrow().iter() {
            let name = format!("{owner}.{key}");
            let data = value.clone();
            values.insert(name, data);
        }
    }
    let errors = registry
        .failures
        .iter()
        .map(|(name, reason)| format!("Listener {name}: {reason}"))
        .collect();
    let scenarios = registry
        .entries
        .iter()
        .map(|(owner, active)| (owner.clone(), std::sync::Arc::clone(&active.scenarios)))
        .collect();
    let next = Snapshot {
        errors,
        mailboxes,
        scenarios,
        values,
    };
    updates.send_if_modified(|current| {
        if *current == next {
            return false;
        }
        *current = next;
        true
    });
}

async fn output(registry: &mut Registry) {
    let waiting = registry
        .entries
        .iter_mut()
        .map(|(name, active)| async move {
            let result = tokio::select! {
                value = active.facts.changed() => value.map_err(|error| error.to_string()),
                Some(reason) = active.errors.recv() => Err(reason),
            };
            (name.clone(), result)
        });
    let mut responses: FuturesUnordered<_> = waiting.collect();
    let Some((name, result)) = responses.next().await else {
        return std::future::pending().await;
    };
    drop(responses);
    if let Err(reason) = result {
        if registry.entries.get(&name).is_some_and(|active| {
            active.facts.has_changed().is_err_and(|error| {
                tracing::debug!(%error);
                true
            })
        }) {
            registry.entries.remove(&name);
            registry.sources.remove(&name);
        }
        registry.failures.insert(name, reason);
    }
}

fn broadcast(registry: &mut Registry, signal: &Lifecycle) {
    match signal {
        Lifecycle::Started(_, turn) => {
            let current = turn.clone();
            registry.turn = Some(current);
        }
        Lifecycle::Opened(_)
        | Lifecycle::Attached(_)
        | Lifecycle::Finished(_)
        | Lifecycle::Closing => {
            registry.turn = None;
        }
        Lifecycle::Accepted
        | Lifecycle::Submitted(_)
        | Lifecycle::ToolSettled { .. }
        | Lifecycle::AttemptFinished(_)
        | Lifecycle::Settled(_, _)
        | Lifecycle::WorkerTransition { .. }
        | Lifecycle::PromptOpened(_)
        | Lifecycle::PromptClosed(_) => {}
    }
    registry.entries.retain(|name, active| {
        let update = signal.clone();
        match actor::send(&active.actor, update) {
            Ok(()) => true,
            Err(error) => {
                let id = name.clone();
                registry.failures.insert(id, error);
                registry.sources.remove(name);
                false
            }
        }
    });
}

async fn follow(
    factory: Factory,
    mut incoming: mpsc::Receiver<Lifecycle>,
    updates: channel::Sender<Snapshot>,
    offers: channel::Sender<Option<Catalog>>,
    mut reserved: channel::Receiver<Option<BTreeSet<String>>>,
) {
    let Some(Lifecycle::Opened(open_reason)) = incoming.recv().await else {
        return;
    };
    let mut edits = match watch::listeners(&factory.directory) {
        Ok(edits) => edits,
        Err(error) => {
            let reason = error.to_string();
            updates.send_modify(|current| current.errors.push(reason));
            return;
        }
    };
    let mut registry = Registry::default();
    let mut opening = true;
    let mut backlog = Vec::new();
    let mut pending = Pending::new();
    loop {
        tokio::select! {
            biased;
            () = updates.closed() => return,
            result=reserved.changed()=>{if let Err(error)=result{tracing::debug!(%error);break;}}
            () = watch::changed(&mut edits) => {
                if !pending.is_empty() {
                    opening = false;
                    backlog.clear();
                }
                pending = scan(&factory);
            }
            next = incoming.recv(), if backlog.len() < actor::CAPACITY => {
                let Some(signal) = next else {break;};
                broadcast(&mut registry, &signal);
                if matches!(signal, Lifecycle::Closing) {break;}
                if opening {
                    backlog.push(signal);
                }
                if !opening && !pending.is_empty() {
                    edits.mark_changed();
                }
            }
            Some(change) = pending.next() => {
                if edits.has_changed().is_ok_and(|value|value) {continue;}
                match change {
                    Change::Discovered(Ok(paths)) => {
                        let initial = if opening {
                            Lifecycle::Opened(open_reason)
                        } else {
                            Lifecycle::Attached(registry.turn.clone())
                        };
                        schedule(&mut registry,paths,&factory,&initial,&pending);
                    }
                    Change::Discovered(Err(error)) => {
                        let name = String::new();
                        let message = error.to_string();
                        registry.failures.insert(name, message);
                    }
                    Change::Prepared(name, result) => {
                        let names = reserved.borrow().clone();
                        let taken = names.as_ref();
                        activate(&mut registry, name, *result, &backlog, taken).await;
                        drop(names);
                    }
                }
                if pending.is_empty() {
                    opening = false;
                    backlog.clear();
                }
            }
            () = output(&mut registry) => {}
        }
        if pending.is_empty()
            && !opening
            && let Some(names) = reserved.borrow().as_ref()
        {
            registry.entries.retain(|name, active| {
                if let Some(key) = active.tools.keys().find(|key| names.contains(*key)) {
                    let id = name.clone();
                    let reason = format!("Tool already registered: {key}");
                    registry.failures.insert(id, reason);
                    registry.sources.remove(name);
                    return false;
                }
                true
            });
            let catalog = registry
                .entries
                .values()
                .flat_map(|active| {
                    active.tools.iter().map(|(name, schema)| {
                        (name.clone(), schema.clone(), actor::endpoint(&active.actor))
                    })
                })
                .collect();
            let ready = Some(catalog);
            offers.send_replace(ready);
        }
        publish(&registry, &updates);
    }
    updates.send_modify(clear_live_state);
}

fn clear_live_state(current: &mut Snapshot) {
    current.scenarios.clear();
    current.mailboxes.clear();
    current.values.clear();
}

#[cfg(test)]
mod tests {
    use super::{Snapshot, View, channel, debug};
    use pank_gleam::contracts::listener::{Presentation, Preview};
    use std::{collections::BTreeMap, sync::Arc};

    #[test]
    fn plan_review_is_orchestrator_only() {
        let key = String::from("goal.phase");
        let subscriptions = [super::Subscription::PlanReview(key)];
        assert!(!super::eligible(&subscriptions, false));
        assert!(super::eligible(&subscriptions, true));
    }

    fn snapshot(body: &str) -> Snapshot {
        let mut snapshot = Snapshot::default();
        let text = body.to_owned();
        let notice = Presentation::Notice(text);
        let mut preview = Preview::default();
        preview.rows.push(notice);
        let owner = String::from("listener");
        let name = String::from("notice");
        let entries = BTreeMap::from([(name, preview)]);
        let scenarios = Arc::new(entries);
        snapshot.scenarios.insert(owner, scenarios);
        snapshot
    }

    #[test]
    fn preview_tracks_reloads_without_changing_other_views() {
        let initial = snapshot("before");
        let (updates, receiver) = channel::channel(initial);
        let controls = debug::selection();
        let local = receiver.clone();
        let connected = Some((local, controls));
        let view = View(connected);
        let independent = debug::selection();
        let other = Some((receiver, independent));
        let other = View(other);
        let list = super::tool(&view, r#"{"action":"list"}"#);
        assert!(matches!(list, Ok(debug::Feedback::Listed(names)) if names == "listener.notice"));
        let messages = Vec::new();
        let sample = pank_gleam::contracts::scenario::Preview::Messages(messages);
        let catalog = BTreeMap::from([("feedback".into(), sample)]);
        let names = BTreeMap::from([("messages".into(), Arc::new(catalog))]);
        assert!(super::surfaces(&view, names.clone()).is_none());
        let selected = super::tool(
            &view,
            r#"{"action":"show","scenario":"ui.messages.feedback"}"#,
        );
        assert!(matches!(selected, Ok(debug::Feedback::Changed)));
        assert!(
            super::tool(
                &other,
                r#"{"action":"show","scenario":"ui.messages.feedback"}"#
            )
            .is_err()
        );
        assert!(super::drain(&view).is_empty());
        assert_eq!(
            super::surfaces(&view, names).as_deref(),
            Some("ui.messages.feedback")
        );
        let shown = super::tool(&view, r#"{"action":"show","scenario":"listener.notice"}"#);
        assert!(matches!(shown, Ok(debug::Feedback::Changed)));
        assert!(super::tool(&view, r#"{"action":"show","scenario":"missing"}"#).is_err());
        assert!(super::drain(&other).is_empty());
        super::tool(&view, r#"{"action":"show","scenario":"listener.notice"}"#)
            .expect("show notice");
        let next = snapshot("after");
        updates.send_replace(next);
        let events = super::drain(&view);
        assert_eq!(events.len(), 2);
        assert!(events.iter().all(|event| matches!(event, debug::Event::Present(Presentation::Notice(text)) if text == "before")));
        assert!(super::drain(&view).is_empty());
        super::tool(&view, r#"{"action":"clear"}"#).expect("clear preview");
        super::tool(&view, r#"{"action":"show","scenario":"listener.notice"}"#)
            .expect("show notice");
        assert!(
            matches!(super::drain(&view).as_slice(), [debug::Event::Clear, debug::Event::Present(Presentation::Notice(text))] if text == "after")
        );
    }
}
