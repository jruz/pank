use crate::config;
use notify::Watcher as _;
use std::{
    collections, fs, io,
    path::{self, PathBuf},
    time::Duration,
};
use tokio::sync::{mpsc, watch};

const SETTLE: Duration = Duration::from_millis(20);

pub type Changes = watch::Receiver<u64>;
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
    directories: Vec<PathBuf>,
    files: Vec<PathBuf>,
}

struct Observation {
    active: collections::BTreeSet<PathBuf>,
    links: collections::BTreeSet<PathBuf>,
    targets: Targets,
    watcher: notify::RecommendedWatcher,
}

fn is_script(path: &path::Path) -> bool {
    path.extension().is_some_and(|kind| kind == "scm")
}

fn existing(directory: &path::Path) -> Option<PathBuf> {
    directory
        .ancestors()
        .find(|ancestor| ancestor.is_dir())
        .map(path::Path::to_path_buf)
}

fn scripts(directory: &path::Path) -> io::Result<Vec<PathBuf>> {
    if !directory.is_dir() {
        let none = Vec::new();
        return Ok(none);
    }
    fs::read_dir(directory)?
        .map(|entry| entry.map(|item| item.path()))
        .filter(|entry| entry.as_ref().map_or(true, |path| is_script(path)))
        .collect()
}

fn links(targets: &Targets) -> io::Result<collections::BTreeSet<PathBuf>> {
    let mut files = targets.files.clone();
    for directory in &targets.directories {
        let discovered = scripts(directory)?;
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
        .iter()
        .map(PathBuf::as_path)
        .chain(parents)
        .filter_map(existing)
        .collect()
}

fn synchronize(observation: &mut Observation) -> Result<(), Error> {
    observation.links = links(&observation.targets)?;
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
        let contained = is_script(path)
            && path
                .parent()
                .is_some_and(|parent| targets.directories.iter().any(|item| item == parent));
        contained
            || targets.files.contains(path)
            || observation.links.contains(path)
            || targets
                .directories
                .iter()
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

async fn observe(mut observation: Observation, mut events: Events, changes: watch::Sender<u64>) {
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
        changes.send_modify(|revision| *revision += 1);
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
    let (changes, mut receiver) = watch::channel(0);
    receiver.mark_changed();
    let task = observe(observation, events, changes);
    tokio::spawn(task);
    Ok(receiver)
}

pub fn extensions(directory: &path::Path) -> Result<Changes, Error> {
    let root = path::absolute(directory)?;
    let providers = root.join("providers");
    let files = config::selected()?;
    let targets = Targets {
        directories: vec![root, providers],
        files,
    };
    follow(targets)
}

pub fn files(paths: &[PathBuf]) -> Result<Changes, Error> {
    let files = paths.iter().map(path::absolute).collect::<Result<_, _>>()?;
    let targets = Targets {
        directories: Vec::new(),
        files,
    };
    follow(targets)
}

pub async fn after(changes: &mut Changes, seen: Option<u64>) -> u64 {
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
