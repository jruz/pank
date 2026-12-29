use super::actor::{self, Lifecycle};

use crate::{config, local_text, watch};
use futures_util::{StreamExt as _, future::BoxFuture, stream::FuturesUnordered};
use pank_gleam::contracts::sources::Facts as CustomFacts;
use pank_gleam::{
    self as gleam,
    contracts::{
        self,
        listener::{
            LISTENER, Outcome, PromptKind, Reply, Request, StartReason, TurnOrigin, WorkerState,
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

const BUNDLED: [(&str, &str); 1] = [(
    "lifecycle",
    include_str!("../../extensions/src/listeners/lifecycle.gleam"),
)];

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
}

#[derive(Clone)]
pub struct Factory {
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
pub struct View(Option<channel::Receiver<Snapshot>>);

#[derive(Clone, Default, PartialEq)]
struct Snapshot {
    errors: Vec<String>,
    values: CustomFacts,
}

#[derive(Clone)]
enum Source {
    Bundled(&'static str),
    File(PathBuf),
}

#[derive(Clone)]
pub enum Signal {
    Attempt(Outcome),
    Close,
    Finish(Outcome),
    Open(StartReason),
    PromptClosed(PromptKind),
    PromptOpened(PromptKind),
    Settled(TurnOrigin, Outcome),
    Start(TurnOrigin),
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

type Definitions = BTreeMap<String, serde_json::Value>;
type Catalog = Vec<(String, serde_json::Value, Endpoint)>;
struct Active {
    actor: actor::Actor,
    errors: mpsc::Receiver<String>,
    facts: channel::Receiver<CustomFacts>,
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
    source: String,
    tools: Definitions,
}

enum Change {
    Discovered(io::Result<BTreeMap<String, PathBuf>>),
    Prepared(String, Box<Result<Option<Candidate>, Error>>),
}

type Pending = FuturesUnordered<BoxFuture<'static, Change>>;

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
pub async fn tools(link: &Link) -> Result<Catalog, String> {
    let mut current = link.catalog.clone();
    let result = current
        .wait_for(Option::is_some)
        .await
        .map_err(|error| error.to_string())?;
    result
        .clone()
        .ok_or_else(|| String::from("Listener registry closed"))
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
    }
}

pub fn connect(factory: &Factory) -> Link {
    let (events, incoming) = mpsc::channel(128);
    let initial = Snapshot::default();
    let (updates, receiver) = channel::channel(initial);
    let runtime = factory.clone();
    let (offers, catalog) = channel::channel(None);
    let (reserved, names) = channel::channel(None);
    let task = follow(runtime, incoming, updates, offers, names);
    tokio::spawn(task);
    let current = Some(receiver);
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

pub fn values(view: &View) -> CustomFacts {
    match &view.0 {
        Some(current) => current.borrow().values.clone(),
        None => CustomFacts::new(),
    }
}

pub fn errors(view: &View) -> Vec<String> {
    match &view.0 {
        Some(current) => current.borrow().errors.clone(),
        None => Vec::new(),
    }
}

pub async fn changed(view: &mut View) {
    if let Some(current) = &mut view.0 {
        match current.changed().await {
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

async fn prepare(
    session: &mut gleam::Session,
    name: &str,
    source_input: Source,
    previous: Option<&String>,
    event: Lifecycle,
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
        subscriptions,
    } = contracts::request(&mut feature, Request::Register).await?
    else {
        return Err(Error::Registration);
    };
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
    let setup = actor::Setup {
        caller,
        errors,
        facts,
        feature,
        state: initial,
        subscriptions,
    };
    let prepared = actor::prepare(setup, event).await?;
    let candidate = Candidate {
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
    session: &gleam::Session,
    initial: &Lifecycle,
    pending: &Pending,
    reserved: &channel::Receiver<Option<BTreeSet<String>>>,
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
        let mut names = reserved.clone();
        let mut runtime = session.clone();
        let event = initial.clone();
        let previous = registry.sources.get(&name).cloned();
        let task = async move {
            let known = previous.as_ref();
            let result = prepare(&mut runtime, &name, source_input, known, event).await;
            if matches!(&result,Ok(Some(candidate)) if !candidate.tools.is_empty())
                && let Err(error) = names.wait_for(Option::is_some).await
            {
                tracing::debug!(%error);
                let failed = Err(Error::Registration);
                let rejection = Box::new(failed);
                return Change::Prepared(name, rejection);
            }
            let change = Box::new(result);
            Change::Prepared(name, change)
        };
        let request = Box::pin(task);
        pending.push(request);
    }
}

fn activate(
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
    let actor = match actor::start(candidate.prepared, backlog) {
        Ok(actor) => actor,
        Err(reason) => {
            registry.failures.insert(name, reason);
            return;
        }
    };
    let active = Active {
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
    for (owner, active) in &registry.entries {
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
    let next = Snapshot { errors, values };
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
        Lifecycle::ToolSettled { .. }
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
    reserved: channel::Receiver<Option<BTreeSet<String>>>,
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
                        schedule(&mut registry,paths,&factory.session,&initial,&pending,&reserved);
                    }
                    Change::Discovered(Err(error)) => {
                        let name = String::new();
                        let message = error.to_string();
                        registry.failures.insert(name, message);
                    }
                    Change::Prepared(name, result) => {
                        let names = reserved.borrow();
                        let taken = names.as_ref();
                        activate(&mut registry, name, *result, &backlog, taken);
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
        if pending.is_empty() && !opening {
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
    let empty = Snapshot::default();
    updates.send_replace(empty);
}
