use super::actor::{self, Lifecycle};

use crate::{config, local_text, watch};
use futures_util::{StreamExt as _, future::BoxFuture, stream::FuturesUnordered};
use pank_gleam::contracts::sources::Facts as CustomFacts;
use pank_gleam::{
    self as gleam,
    contracts::{
        self,
        listener::{LISTENER, Outcome, Reply, Request},
    },
    domain,
};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};
use tokio::sync::{mpsc, watch as channel};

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
    events: mpsc::Sender<Lifecycle>,
    view: View,
}

#[derive(Clone, Default)]
pub struct View(Option<channel::Receiver<Snapshot>>);

#[derive(Clone, Default, PartialEq)]
struct Snapshot {
    errors: Vec<String>,
    values: CustomFacts,
}

#[derive(Clone, Copy)]
pub enum Signal {
    Close,
    Finish(Outcome),
    Open,
    Start,
}

struct Active {
    actor: actor::Actor,
    errors: mpsc::Receiver<String>,
    facts: channel::Receiver<CustomFacts>,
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
}

enum Change {
    Discovered(io::Result<BTreeMap<String, PathBuf>>),
    Prepared(String, Box<Result<Option<Candidate>, Error>>),
}

type Pending = FuturesUnordered<BoxFuture<'static, Change>>;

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
    let task = follow(runtime, incoming, updates);
    tokio::spawn(task);
    let current = Some(receiver);
    let view = View(current);
    Link {
        events,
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
    link.boundary.send_replace(());
    let event = match signal {
        Signal::Open => Lifecycle::Opened,
        Signal::Close => Lifecycle::Closing,
        Signal::Start => {
            let turn = link.boundary.subscribe();
            Lifecycle::Started(turn)
        }
        Signal::Finish(result) => Lifecycle::Finished(result),
    };
    if let Err(error) = link.events.try_send(event) {
        tracing::error!(%error, "Cannot deliver listener event");
    }
}

async fn prepare(
    session: &mut gleam::Session,
    name: &str,
    path: &Path,
    previous: Option<&String>,
    event: Lifecycle,
) -> Result<Option<Candidate>, Error> {
    let source = local_text::read(path).await?;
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
) {
    registry.entries.retain(|name, _| paths.contains_key(name));
    registry.sources.retain(|name, _| paths.contains_key(name));
    registry.failures.retain(|name, _| paths.contains_key(name));
    for (name, path) in paths {
        let mut runtime = session.clone();
        let event = initial.clone();
        let previous = registry.sources.get(&name).cloned();
        let task = async move {
            let known = previous.as_ref();
            let result = prepare(&mut runtime, &name, &path, known, event).await;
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
    let actor = match actor::start(candidate.prepared, backlog) {
        Ok(actor) => actor,
        Err(reason) => {
            registry.failures.insert(name, reason);
            return;
        }
    };
    let active = Active {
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
    registry.turn = match signal {
        Lifecycle::Started(turn) => {
            let current = turn.clone();
            Some(current)
        }
        Lifecycle::Opened
        | Lifecycle::Attached(_)
        | Lifecycle::Finished(_)
        | Lifecycle::Closing => None,
    };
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
) {
    if !matches!(incoming.recv().await, Some(Lifecycle::Opened)) {
        return;
    }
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
                        let initial = if opening { Lifecycle::Opened } else { Lifecycle::Attached(registry.turn.clone()) };
                        schedule(&mut registry, paths, &factory.session, &initial, &pending);
                    }
                    Change::Discovered(Err(error)) => {
                        let name = String::new();
                        let message = error.to_string();
                        registry.failures.insert(name, message);
                    }
                    Change::Prepared(name, result) => activate(&mut registry, name, *result, &backlog),
                }
                if pending.is_empty() {
                    opening = false;
                    backlog.clear();
                }
            }
            () = output(&mut registry) => {}
        }
        publish(&registry, &updates);
    }
    let empty = Snapshot::default();
    updates.send_replace(empty);
}
