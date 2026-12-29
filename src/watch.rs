use crate::config;
use notify::Watcher as _;
use std::{
    collections, fs, io,
    path::{self, PathBuf},
    time::Duration,
};
use tokio::sync::{mpsc, watch};

const SETTLE: Duration = Duration::from_millis(20);

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Revision(u64);

pub type Changes = watch::Receiver<Revision>;
type Events = mpsc::UnboundedReceiver<notify::Result<notify::Event>>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("Cannot watch files: {0}")]
    Notify(#[from] notify::Error),
}

#[derive(Default)]
struct Targets {
    directories: collections::BTreeMap<PathBuf, &'static str>,
    files: Vec<PathBuf>,
    registrations: Option<(PathBuf, &'static str)>,
}

struct Observation {
    active: collections::BTreeSet<PathBuf>,
    links: collections::BTreeSet<PathBuf>,
    targets: Targets,
    watcher: notify::RecommendedWatcher,
}

fn has_kind(path: &path::Path, expected: &str) -> bool {
    path.extension().is_some_and(|kind| kind == expected)
}

fn existing(directory: &path::Path) -> Option<PathBuf> {
    directory
        .ancestors()
        .find(|ancestor| ancestor.is_dir())
        .map(path::Path::to_path_buf)
}

fn sources(directory: &path::Path, kind: &str) -> io::Result<Vec<PathBuf>> {
    if !directory.is_dir() {
        let none = Vec::new();
        return Ok(none);
    }
    fs::read_dir(directory)?
        .map(|entry| entry.map(|item| item.path()))
        .filter(|entry| entry.as_ref().map_or(true, |path| has_kind(path, kind)))
        .collect()
}

fn links(targets: &Targets) -> io::Result<collections::BTreeSet<PathBuf>> {
    let mut files = targets.files.clone();
    for (directory, kind) in &targets.directories {
        let discovered = sources(directory, kind)?;
        files.extend(discovered);
    }
    files
        .into_iter()
        .filter(|file| file.is_symlink() && file.exists())
        .map(fs::canonicalize)
        .collect()
}

fn desired(
    targets: &Targets,
    linked: &collections::BTreeSet<PathBuf>,
) -> collections::BTreeSet<PathBuf> {
    let parents = targets
        .files
        .iter()
        .chain(linked)
        .filter_map(|file| file.parent());
    targets
        .directories
        .keys()
        .map(PathBuf::as_path)
        .chain(parents)
        .filter_map(existing)
        .collect()
}

fn synchronize(observation: &mut Observation) -> Result<(), Error> {
    let targets = &mut observation.targets;
    if let Some((root, file)) = &targets.registrations {
        targets
            .files
            .retain(|path| !path.starts_with(root) || !path.ends_with(file));
        if root.is_dir() {
            for entry in fs::read_dir(root)? {
                let directory = entry?.path();
                if directory.is_dir() {
                    let path = directory.join(file);
                    targets.files.push(path);
                }
            }
        }
    }
    observation.links = links(targets)?;
    let next = desired(&observation.targets, &observation.links);
    for stale in observation.active.difference(&next) {
        if let Err(error) = observation.watcher.unwatch(stale) {
            tracing::debug!(%error);
        }
    }
    for added in next.difference(&observation.active) {
        observation
            .watcher
            .watch(added, notify::RecursiveMode::NonRecursive)?;
    }
    observation.active = next;
    Ok(())
}

fn relevant(observation: &Observation, event: &notify::Event) -> bool {
    use notify::event::{AccessKind, AccessMode, EventKind};
    if matches!(event.kind, EventKind::Access(kind) if kind != AccessKind::Close(AccessMode::Write))
    {
        return false;
    }
    let targets = &observation.targets;
    event.paths.iter().any(|path| {
        let contained = path
            .parent()
            .and_then(|parent| targets.directories.get(parent))
            .is_some_and(|kind| has_kind(path, kind));
        contained
            || targets
                .registrations
                .as_ref()
                .is_some_and(|(root, _)| path.parent() == Some(root))
            || targets.files.contains(path)
            || observation.links.contains(path)
            || targets
                .directories
                .keys()
                .chain(&targets.files)
                .any(|target| target.starts_with(path))
    })
}

fn forget_replaced(observation: &mut Observation, event: &notify::Event) {
    use notify::event::{EventKind, ModifyKind};
    if matches!(
        event.kind,
        EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
    ) {
        for path in &event.paths {
            observation.active.remove(path);
        }
    }
}

fn receive(observation: &mut Observation, received: notify::Result<notify::Event>) -> bool {
    match received {
        Ok(event) => {
            forget_replaced(observation, &event);
            event.need_rescan() || relevant(observation, &event)
        }
        Err(error) => {
            tracing::error!(%error);
            true
        }
    }
}

fn drain(observation: &mut Observation, events: &mut Events) {
    loop {
        match events.try_recv() {
            Ok(queued) => receive(observation, queued),
            Err(error) => {
                tracing::trace!(%error);
                return;
            }
        };
    }
}

async fn observe(
    mut observation: Observation,
    mut events: Events,
    changes: watch::Sender<Revision>,
) {
    loop {
        let received = tokio::select! {
            () = changes.closed() => return,
            event = events.recv() => event,
        };
        let Some(event) = received else {
            return;
        };
        if !receive(&mut observation, event) {
            continue;
        }
        tokio::time::sleep(SETTLE).await;
        drain(&mut observation, &mut events);
        if let Err(error) = synchronize(&mut observation) {
            tracing::error!(%error);
        }
        changes.send_modify(|revision| revision.0 += 1);
    }
}

fn follow(targets: Targets) -> Result<Changes, Error> {
    let (sender, events) = mpsc::unbounded_channel();
    let watcher = notify::recommended_watcher(move |event| {
        if let Err(error) = sender.send(event) {
            tracing::debug!(%error);
        }
    })?;
    let mut observation = Observation {
        active: collections::BTreeSet::new(),
        links: collections::BTreeSet::new(),
        targets,
        watcher,
    };
    synchronize(&mut observation)?;
    let initial = Revision(0);
    let (changes, mut receiver) = watch::channel(initial);
    receiver.mark_changed();
    let task = observe(observation, events, changes);
    tokio::spawn(task);
    Ok(receiver)
}

pub fn extensions(directory: &path::Path) -> Result<Changes, Error> {
    let root = path::absolute(directory)?;
    let providers = root.join("providers");
    let catalogs = config::catalogs().map_err(io::Error::other)?;
    let settings = config::settings_path()?;
    let mut files = Vec::from_iter(settings);
    if config::discover() {
        for handler in crate::providers::handlers()? {
            let file = root.join(handler.file);
            files.push(file);
        }
    }
    for (_, selected) in config::selected_providers() {
        let file = path::absolute(selected)?;
        files.push(file);
    }
    for name in ["models.gleam", "accounts.gleam", "mcp.gleam"] {
        match config::gleam(name) {
            Some(selected) => {
                let absolute = path::absolute(selected)?;
                files.push(absolute);
            }
            None if config::discover() => {
                let discovered = root.join(name);
                files.push(discovered);
            }
            None => {}
        }
    }
    let targets = Targets {
        registrations: config::discover().then(|| (providers.clone(), "catalog.gleam")),
        directories: [(root, "gleam"), (providers, "gleam"), (catalogs, "json")].into(),
        files,
    };
    follow(targets)
}

pub fn commands(directory: &path::Path) -> Result<Changes, Error> {
    let root = path::absolute(directory)?;
    let mut targets = Targets::default();
    let commands = match config::gleam("commands.gleam") {
        Some(path) => {
            let file = path::absolute(path)?;
            Some(file)
        }
        None if config::discover() => {
            let file = root.join("commands.gleam");
            Some(file)
        }
        None => None,
    };
    targets.files.extend(commands);
    if config::discover() {
        let providers = root.join(config::PROVIDERS);
        targets.registrations = Some((providers.clone(), "commands.gleam"));
        targets.directories.insert(providers, "gleam");
    }
    for (key, selected) in config::selected_providers() {
        if key.ends_with("/commands.gleam") {
            let file = path::absolute(selected)?;
            targets.files.push(file);
        }
    }
    follow(targets)
}

pub fn listeners(root: &path::Path) -> Result<Changes, Error> {
    let mut targets = Targets::default();
    if config::discover() {
        let root = path::absolute(root)?;
        let directory = root.join(config::LISTENERS);
        targets.directories.insert(directory, "gleam");
    }
    for (_, file) in config::selected_listeners() {
        let selected = path::absolute(file)?;
        targets.files.push(selected);
    }
    follow(targets)
}

pub fn files(paths: &[PathBuf]) -> Result<Changes, Error> {
    let files = paths.iter().map(path::absolute).collect::<Result<_, _>>()?;
    let targets = Targets {
        registrations: None,
        directories: collections::BTreeMap::new(),
        files,
    };
    follow(targets)
}

pub async fn after(changes: &mut Changes, seen: Option<Revision>) -> Revision {
    let latest = changes
        .wait_for(|revision| Some(*revision) != seen)
        .await
        .map(|revision| *revision);
    match latest {
        Ok(revision) => revision,
        Err(error) => {
            tracing::error!(%error);
            std::future::pending().await
        }
    }
}

pub async fn changed(changes: &mut Changes) {
    if let Err(error) = changes.changed().await {
        tracing::error!(%error);
        std::future::pending::<()>().await;
    }
}
