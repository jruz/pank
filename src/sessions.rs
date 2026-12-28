use crate::context::{self, Conversation};
use crate::digest;
use crate::identity;
use crate::journal::{self, Pending, Stamp, Target};
use crate::operation::{self, Calls, Change, Operation};
use crate::runtime;
use serde_json::{Value, json};
use std::{
    collections, fs,
    io::{self, BufRead as _, Write as _},
    os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _},
    path::{Path, PathBuf},
    time,
};

pub type Error = journal::Error;
pub type Journal = journal::Journal;

#[derive(Clone, Debug)]
pub enum Opening {
    Exact(Identifier),
    Fresh,
    Latest,
    Reference(String),
    Resume(String),
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Preview {
    Damaged(String),
    Text(String),
}

pub enum Scope {
    All,
    Project(String),
}

pub struct CatalogEntry {
    pub active: u64,
    pub current: bool,
    pub id: String,
    pub project: String,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Entry {
    pub active: u64,
    pub id: String,
    #[serde(flatten)]
    pub preview: Preview,
}

#[derive(Clone, Debug)]
pub struct Identifier(String);

struct Candidate {
    file: PathBuf,
    modified: time::SystemTime,
}

#[derive(Default)]
struct Log {
    end: u64,
    entries: collections::HashMap<String, Value>,
    head: Option<String>,
}
struct Batch {
    create: bool,
    entries: Vec<Value>,
    location: Target,
    parent: Option<String>,
    revision: Option<String>,
    source: Option<String>,
    stamp: Option<Stamp>,
}

fn stamp(meta: &fs::Metadata) -> Stamp {
    let device = meta.dev();
    let inode = meta.ino();
    let length = meta.len();
    let seconds = meta.ctime();
    let nanos = meta.ctime_nsec();
    Stamp(device, inode, length, seconds, nanos)
}

#[must_use]
pub fn journal(root: &Path, project: &str, id: &str) -> Journal {
    let location = target(root, project, id);
    Journal {
        target: Some(location),
        ..Journal::default()
    }
}

pub fn identifier(value: &str) -> Result<Identifier, &'static str> {
    if !uuid(value) {
        return Err("expected a UUID in xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx form");
    }
    let id = value.to_ascii_lowercase();
    let key = Identifier(id);
    Ok(key)
}

#[must_use]
pub fn root(directory: &Path) -> PathBuf {
    match &crate::config::options().session_dir {
        Some(selected) => selected.clone(),
        None => directory.join("sessions"),
    }
}

#[must_use]
pub fn subagents(directory: &Path) -> PathBuf {
    let base = match &crate::config::options().session_dir {
        Some(selected) => selected.as_path(),
        None => directory,
    };
    base.join("subagents")
}

pub async fn exact(root: &Path, project: &str, id: &Identifier) -> Result<Conversation, Error> {
    let mut conversation = match load(root, project, &id.0).await {
        Ok(saved) => saved,
        Err(error) if missing(&error) => {
            tracing::debug!(%error, "Creating named session");
            Conversation::default()
        }
        Err(error) => return Err(error),
    };
    let location = target(root, project, &id.0);
    conversation.journal.target = Some(location);
    Ok(conversation)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

#[must_use]
pub fn directory(root: &Path, project: &str) -> PathBuf {
    let key = digest::text(project);
    root.join(format!("project-{key}"))
}

#[must_use]
pub fn target(root: &Path, project: &str, id: &str) -> Target {
    Target {
        root: root.to_path_buf(),
        project: project.to_owned(),
        id: id.to_owned(),
    }
}

fn field<'item>(item: &'item Value, key: &str) -> Result<&'item str, Error> {
    item.get(key)
        .and_then(Value::as_str)
        .ok_or(Error::InvalidSession)
}

fn decode(session: Value) -> Result<Conversation, Error> {
    let Ok(saved) = serde_json::from_value::<Conversation>(session) else {
        return Err(Error::InvalidSession);
    };
    if !context::valid_projection(&saved)
        || saved.omitted.contains(&0)
        || saved
            .omitted
            .last()
            .is_some_and(|last| *last > context::turns(&saved))
    {
        return Err(Error::InvalidSession);
    }
    Ok(saved)
}

fn parse(bytes: &[u8], project: &str, id: &str) -> Result<Log, Error> {
    let mut log = Log::default();
    let mut committed = collections::HashMap::new();
    let mut offset = 0;
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        if line.last() != Some(&b'\n') {
            break;
        }
        offset += line.len();
        let entry: Value = serde_json::from_slice(line)?;
        let key = field(&entry, "id")?.to_owned();
        let kind = field(&entry, "type")?;
        if log.entries.is_empty() && committed.is_empty() {
            if kind != "pank_session"
                || entry.get("version") != Some(&json!(1_u8))
                || key != id
                || field(&entry, "project")? != project
            {
                return Err(Error::InvalidSession);
            }
        } else {
            let ancestor = field(&entry, "parentId")?;
            if !committed.contains_key(ancestor) && !log.entries.contains_key(ancestor) {
                return Err(Error::InvalidSession);
            }
        }
        if kind == "checkpoint" {
            let head = key.clone();
            log.head = Some(head);
            log.end = u64::try_from(offset)?;
        }
        if committed.contains_key(&key) || log.entries.insert(key, entry).is_some() {
            return Err(Error::InvalidSession);
        }
        if log.end == u64::try_from(offset)? {
            let entries = log.entries.drain();
            committed.extend(entries);
        }
    }
    log.entries = committed;
    Ok(log)
}

fn restore(mut log: Log, branch: Option<&str>, location: Target) -> Result<Conversation, Error> {
    let active = log.head.as_deref().ok_or(Error::NotFound)?;
    let tip = match branch {
        Some(selected) => selected,
        None => active,
    }
    .to_owned();
    let first = tip.clone();
    let mut next = Some(first);
    let mut entries = Vec::new();
    while let Some(key) = next {
        let entry = log.entries.remove(&key).ok_or(Error::NotFound)?;
        next = entry
            .get("parentId")
            .and_then(Value::as_str)
            .map(str::to_owned);
        entries.push(entry);
    }
    let mut state = json!({"history":[]});
    let mut history = Vec::new();
    let mut journal = Journal {
        revision: log.head,
        tip: Some(tip),
        ..Journal::default()
    };
    for mut entry in entries.into_iter().rev() {
        match field(&entry, "type")? {
            "pank_session" => {
                journal.source = entry
                    .get("sourceSessionId")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
            }
            "extension" => journal.extensions.push(entry),
            "operation" => {
                let change = operation::decode(entry)?;
                remember(&mut journal.operations, change);
            }
            "request" => {
                let request = serde_json::from_value(entry)?;
                journal.requests.push(request);
            }
            "checkpoint" => state = entry.get_mut("state").ok_or(Error::InvalidSession)?.take(),
            "message" | "tool_call" | "tool_result" => {
                let item = entry
                    .get_mut("provider")
                    .ok_or(Error::InvalidSession)?
                    .take();
                if field(&entry, "type")? != "message" {
                    let index = history.len();
                    journal.records.insert(index, entry);
                }
                history.push(item);
            }
            _ => {}
        }
    }
    journal.length = history.len();
    journal.restored = journal.requests.len();
    *state.get_mut("history").ok_or(Error::InvalidSession)? = Value::Array(history);
    let mut saved = decode(state)?;
    let saved_id = location.id.clone();
    saved.saved_id = Some(saved_id);
    journal.target = Some(location);
    saved.journal = journal;
    finish_pending(&mut saved, "interrupted");
    Ok(saved)
}

fn remember(calls: &mut Calls, change: Change) {
    calls
        .entry(change.call)
        .or_default()
        .insert(change.index, change.operation);
}

fn unrecorded(saved: &Conversation, calls: &Calls) -> Vec<Change> {
    let journal = &saved.journal;
    let settled = calls
        .iter()
        .flat_map(|(call, operations)| {
            operations.iter().map(move |(index, operation)| Change {
                call: call.clone(),
                index: *index,
                operation: *operation,
            })
        })
        .filter(|change| matches!(change.operation, Operation::Settled { .. }))
        .filter(|change| {
            let known = journal.operations.get(&change.call);
            known.is_none_or(|operations| !operations.contains_key(&change.index))
        })
        .collect::<Vec<_>>();
    if settled.is_empty() {
        return settled;
    }
    let owned = journal
        .records
        .values()
        .filter_map(|record| record.get("callId").and_then(Value::as_str))
        .collect::<collections::HashSet<_>>();
    settled
        .into_iter()
        .filter(|change| {
            let call = change.call.as_str();
            owned.contains(call)
        })
        .collect()
}

pub fn record_operations(saved: &mut Conversation, calls: &Calls) -> Result<bool, Error> {
    let changes = unrecorded(saved, calls);
    let recorded = !changes.is_empty();
    for change in changes {
        let entry = operation::encode(&change)?;
        saved.journal.events.extend(entry);
        remember(&mut saved.journal.operations, change);
    }
    Ok(recorded)
}

pub fn finish_pending(saved: &mut Conversation, status: &str) {
    let mut pending = collections::BTreeMap::new();
    for (index, entry) in &saved.journal.records {
        if let Some(id) = entry.get("callId").and_then(Value::as_str) {
            if entry.get("type").and_then(Value::as_str) == Some("tool_call") {
                let key = id.to_owned();
                pending.insert(key, *index);
            } else {
                pending.remove(id);
            }
        }
    }
    let mut ordered = pending.into_iter().collect::<Vec<_>>();
    ordered.sort_by_key(|(_, index)| *index);
    for (id, _) in ordered {
        let content = format!("Tool {status}");
        let record = json!({"type":"tool_result","callId":id,"status":status,"content":content});
        let index = saved.history.len();
        saved.journal.records.insert(index, record);
        saved
            .history
            .push(json!({"type":"tool_result","callId":id,"content":content}));
    }
}

fn candidates(root: &Path, project: &str, id: &str) -> Result<Vec<Candidate>, Error> {
    let native = directory(root, project);
    let legacy = root.join("rust");
    let mut ordered = Vec::new();
    let mut directories = vec![root.to_path_buf()];
    while let Some(dir) = directories.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let file = entry.path();
            let kind = entry.file_type()?;
            if kind.is_dir()
                && dir == root
                && (file == native || !entry.file_name().to_string_lossy().starts_with("project-"))
            {
                directories.push(file);
                continue;
            }
            let extension = if dir == native { "jsonl" } else { "json" };
            if kind.is_symlink()
                || kind.is_dir()
                || file.extension().is_none_or(|ext| ext != extension)
            {
                continue;
            }
            if !id.is_empty()
                && ((dir != native && dir != legacy)
                    || file.file_stem().is_none_or(|name| name != id))
            {
                continue;
            }
            ordered.push((entry.metadata()?.modified()?, file));
        }
    }
    ordered.sort_unstable();
    let files = ordered
        .into_iter()
        .rev()
        .map(|(modified, file)| Candidate { file, modified })
        .collect();
    Ok(files)
}

fn read(
    root: &Path,
    project: &str,
    file: &Path,
    branch: Option<&str>,
) -> Result<Option<Conversation>, Error> {
    let id = file
        .file_stem()
        .and_then(std::ffi::OsStr::to_str)
        .ok_or(Error::InvalidId)?;
    let metadata = fs::metadata(file)?;
    let version = stamp(&metadata);
    let bytes = fs::read(file)?;
    if file.extension().is_some_and(|ext| ext == "jsonl") {
        let log = parse(&bytes, project, id)?;
        let location = target(root, project, id);
        if log.head.is_none() {
            return Ok(None);
        }
        let clean = log.end == version.2;
        let mut saved = restore(log, branch, location)?;
        saved.journal.stamp = clean.then_some(version);
        let found = Some(saved);
        return Ok(found);
    }
    let value: Value = serde_json::from_slice(&bytes)?;
    if field(&value, "project")? != project || branch.is_some() {
        return Ok(None);
    }
    let mut saved = decode(value)?;
    let legacy = root.join("rust");
    if file.parent() == Some(&legacy) && valid_id(id) && !saved.history.is_empty() {
        let key = id.to_owned();
        saved.saved_id = Some(key);
    }
    let found = Some(saved);
    Ok(found)
}

async fn inspect<T>(
    root: &Path,
    project: &str,
    visit: impl FnOnce(&Path, &str) -> Result<T, Error> + Send + 'static,
) -> Result<T, Error>
where
    T: Send + 'static,
{
    let directory = root.to_path_buf();
    let name = project.to_owned();
    tokio::task::spawn_blocking(move || {
        if !directory.try_exists()? {
            return Err(Error::NotFound);
        }
        let lock = fs::File::open(&directory)?;
        lock.lock_shared()?;
        visit(&directory, &name)
    })
    .await?
}

fn resumable(root: &Path, project: &str) -> Result<Vec<(String, Candidate)>, Error> {
    let legacy = root.join("rust");
    let native = directory(root, project);
    let named = candidates(root, project, "")?
        .into_iter()
        .filter(|candidate| {
            let parent = candidate.file.parent();
            parent == Some(&legacy) || parent == Some(&native)
        })
        .filter_map(|candidate| {
            let stem = candidate.file.file_stem()?.to_str()?;
            let id = valid_id(stem).then(|| stem.to_owned())?;
            Some((id, candidate))
        })
        .collect();
    Ok(named)
}

fn first_message(file: &Path) -> Result<Option<String>, Error> {
    let source = fs::File::open(file)?;
    let mut reader = io::BufReader::new(source);
    let mut line = Vec::new();
    let mut committed = false;
    let mut message = None;
    while !(committed && message.is_some())
        && reader.read_until(b'\n', &mut line)? > 0
        && line.ends_with(b"\n")
    {
        let entry: Value = serde_json::from_slice(&line)?;
        committed |= field(&entry, "type")? == "checkpoint";
        if message.is_none() {
            message = entry
                .get("provider")
                .filter(|item| context::user(item))
                .map(context::headline);
        }
        line.clear();
    }
    let text = message.into_iter().collect();
    let confirmed = committed.then_some(text);
    Ok(confirmed)
}

fn preview(root: &Path, project: &str, file: &Path) -> Result<Option<String>, Error> {
    if file.extension().is_some_and(|ext| ext == "jsonl") {
        return first_message(file);
    }
    let saved = read(root, project, file, None)?;
    let text = saved.map(|conversation| {
        conversation
            .history
            .iter()
            .find(|item| context::user(item))
            .map(context::headline)
            .into_iter()
            .collect()
    });
    Ok(text)
}

fn entry(
    root: &Path,
    project: &str,
    (id, candidate): (String, Candidate),
) -> Result<Option<Entry>, Error> {
    let preview = match preview(root, project, &candidate.file) {
        Ok(None) => return Ok(None),
        Ok(Some(text)) => Preview::Text(text),
        Err(error) => {
            let reason = error.to_string();
            Preview::Damaged(reason)
        }
    };
    let active = candidate
        .modified
        .duration_since(time::UNIX_EPOCH)?
        .as_secs();
    let found = Some(Entry {
        active,
        id,
        preview,
    });
    Ok(found)
}

pub async fn entries(root: &Path, project: &str) -> Result<Vec<Entry>, Error> {
    if !tokio::fs::try_exists(root).await? {
        let none = Vec::new();
        return Ok(none);
    }
    inspect(root, project, |path, name| {
        resumable(path, name)?
            .into_iter()
            .filter_map(|found| entry(path, name, found).transpose())
            .collect()
    })
    .await
}

pub async fn list(root: &Path, project: &str) -> Result<String, Error> {
    inspect(root, project, |path, name| {
        let mut lines = Vec::new();
        for (id, candidate) in resumable(path, name)? {
            let Some(saved) = read(path, name, &candidate.file, None)? else {
                continue;
            };
            let count = context::turns(&saved);
            let unit = if count == 1 { "turn" } else { "turns" };
            lines.push(format!("/resume {id}  ({count} {unit})"));
            if lines.len() == 10 {
                break;
            }
        }
        if lines.is_empty() {
            return Err(Error::NotFound);
        }
        let report = lines.join("\n");
        Ok(report)
    })
    .await
}

pub async fn resume(root: &Path, project: &str) -> Result<Conversation, Error> {
    load(root, project, "").await
}

pub async fn load(root: &Path, project: &str, id: &str) -> Result<Conversation, Error> {
    let selector = id.to_owned();
    inspect(root, project, move |path, name| {
        let (key, branch) = match selector.split_once('@') {
            Some((session, entry)) if valid_id(session) && valid_id(entry) => {
                (session, Some(entry))
            }
            None if selector.is_empty() || valid_id(&selector) => (selector.as_str(), None),
            _ => return Err(Error::InvalidId),
        };
        for candidate in candidates(path, name, key)? {
            if let Some(saved) = read(path, name, &candidate.file, branch)? {
                return Ok(saved);
            }
        }
        if selector.is_empty() {
            return Err(Error::NotFound);
        }
        let unknown = Error::Unknown(selector);
        Err(unknown)
    })
    .await
}

pub async fn find(root: &Path, project: &str, id: &str) -> Result<Conversation, Error> {
    if id.is_empty() {
        return Err(Error::InvalidId);
    }
    load(root, project, id).await
}

fn stored_project(root: &Path, file: &Path) -> Result<Option<String>, Error> {
    let source = fs::File::open(file)?;
    let native = file.extension().is_some_and(|ext| ext == "jsonl");
    let header: Value = if native {
        let mut reader = io::BufReader::new(source);
        let mut line = Vec::new();
        reader.read_until(b'\n', &mut line)?;
        if !line.ends_with(b"\n") {
            return Ok(None);
        }
        serde_json::from_slice(&line)?
    } else {
        serde_json::from_reader(source)?
    };
    let Some(name) = header.get("project").and_then(Value::as_str) else {
        return Ok(None);
    };
    let expected = directory(root, name);
    if native
        && (header.get("type").and_then(Value::as_str) != Some("pank_session")
            || file.parent() != Some(&expected))
    {
        return Ok(None);
    }
    let name = name.to_owned();
    let project = Some(name);
    Ok(project)
}

fn files(root: &Path, scope: &Scope) -> Result<Vec<Candidate>, Error> {
    let legacy = root.join("rust");
    let mut files = Vec::new();
    for folder in fs::read_dir(root)? {
        let folder = folder?;
        let dir = folder.path();
        let native = dir != legacy;
        let selected = match scope {
            Scope::All => folder.file_name().to_string_lossy().starts_with("project-"),
            Scope::Project(name) => dir == directory(root, name),
        };
        if (native && !selected) || !folder.file_type()?.is_dir() {
            continue;
        }
        let extension = if native { "jsonl" } else { "json" };
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let file = entry.path();
            if entry.file_type()?.is_symlink()
                || file.extension().is_none_or(|ext| ext != extension)
            {
                continue;
            }
            let metadata = entry.metadata()?;
            if metadata.is_file() {
                let modified = metadata.modified()?;
                files.push(Candidate { file, modified });
            }
        }
    }
    files.sort_unstable_by(|left, right| {
        right
            .modified
            .cmp(&left.modified)
            .then_with(|| left.file.cmp(&right.file))
    });
    Ok(files)
}

fn worker(root: &Path) -> bool {
    root.ends_with("subagents") && crate::config::options().session_dir.as_deref() != Some(root)
}

pub async fn visit<T, F>(
    location: &Target,
    scope: Scope,
    mut results: T,
    mut collect: F,
) -> Result<T, Error>
where
    F: FnMut(&mut T, CatalogEntry, &Conversation) -> bool + Send + 'static,
    T: Send + 'static,
{
    if !tokio::fs::try_exists(&location.root).await? {
        return Ok(results);
    }
    let current = location.id.clone();
    inspect(&location.root, &location.project, move |root, here| {
        for candidate in files(root, &scope)? {
            let file = &candidate.file;
            let Some(id) = file.file_stem().and_then(std::ffi::OsStr::to_str) else {
                continue;
            };
            if !valid_id(id) || (worker(root) && id != current) {
                continue;
            }
            let Some(project) = stored_project(root, file)? else {
                continue;
            };
            if (worker(root) && project != here)
                || matches!(&scope, Scope::Project(name) if name != &project)
            {
                continue;
            }
            let Some(saved) = read(root, &project, file, None)? else {
                continue;
            };
            let active = candidate
                .modified
                .duration_since(time::UNIX_EPOCH)?
                .as_secs();
            let record = CatalogEntry {
                active,
                current: id == current && project == here,
                id: id.to_owned(),
                project,
            };
            if !collect(&mut results, record, &saved) {
                break;
            }
        }
        Ok(results)
    })
    .await
}

pub async fn resolve(
    location: &Target,
    path: Option<String>,
    prefix: &str,
) -> Result<(String, Conversation), Error> {
    let mut target = location.clone();
    if let Some(project) = &path {
        target.project.clone_from(project);
    }
    let requested = prefix.to_owned();
    if worker(&target.root) {
        if !valid_id(prefix) || target.project != location.project || !target.id.starts_with(prefix)
        {
            let unknown = Error::Unknown(requested);
            return Err(unknown);
        }
        let saved = find(&target.root, &target.project, &target.id).await?;
        return Ok((target.id, saved));
    }
    let exact = if path.is_some() {
        find(&target.root, &target.project, prefix).await
    } else {
        transcript(&target, prefix).await
    };
    match exact {
        Ok(saved) => Ok((requested, saved)),
        Err(error) if missing(&error) && valid_id(prefix) => {
            let found = inspect(&target.root, &target.project, move |root, name| {
                let mut selected = None;
                for (id, candidate) in resumable(root, name)? {
                    if !id.starts_with(&requested) {
                        continue;
                    }
                    if let Some(saved) = read(root, name, &candidate.file, None)? {
                        if selected.is_some() {
                            let ambiguous = Error::Ambiguous(requested);
                            return Err(ambiguous);
                        }
                        selected = Some((id, saved));
                    }
                }
                Ok(selected)
            })
            .await?;
            found.ok_or(error)
        }
        Err(error) => Err(error),
    }
}

fn child_project(file: &Path, owner: &str) -> Result<Option<String>, Error> {
    let source = fs::File::open(file)?;
    let mut reader = io::BufReader::new(source);
    let mut line = Vec::new();
    reader.read_until(b'\n', &mut line)?;
    let header: Value = serde_json::from_slice(&line)?;
    if header.get("sourceSessionId").and_then(Value::as_str) != Some(owner) {
        return Ok(None);
    }
    let project = field(&header, "project")?.to_owned();
    let workspace = Some(project);
    Ok(workspace)
}

fn child(root: &Path, owner: &str, id: &str) -> Result<Conversation, Error> {
    let name = format!("{id}.jsonl");
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir()
            || !entry.file_name().to_string_lossy().starts_with("project-")
        {
            continue;
        }
        let dir = entry.path();
        let file = dir.join(&name);
        if !file.try_exists()? || !fs::symlink_metadata(&file)?.is_file() {
            continue;
        }
        let Some(project) = child_project(&file, owner)? else {
            continue;
        };
        if dir != directory(root, &project) {
            return Err(Error::InvalidSession);
        }
        let saved = read(root, &project, &file, None)?.ok_or(Error::NotFound)?;
        if saved.journal.source.as_deref() == Some(owner) {
            return Ok(saved);
        }
    }
    let key = id.to_owned();
    let unknown = Error::Unknown(key);
    Err(unknown)
}

fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

fn missing(error: &Error) -> bool {
    matches!(error, Error::Unknown(_) | Error::NotFound)
}

pub async fn transcript(location: &Target, id: &str) -> Result<Conversation, Error> {
    let saved = find(&location.root, &location.project, id).await;
    let Err(error) = saved else {
        return saved;
    };
    if !missing(&error) {
        return Err(error);
    }
    let root = if crate::config::options().session_dir.as_ref() == Some(&location.root) {
        location.root.join("subagents")
    } else if location.root.ends_with("sessions") {
        location.root.with_file_name("subagents")
    } else {
        return Err(error);
    };
    let child = find_child(&root, &location.id, id).await;
    child.map_err(|reason| if missing(&reason) { error } else { reason })
}

async fn find_child(root: &Path, owner: &str, id: &str) -> Result<Conversation, Error> {
    if owner.is_empty() || !valid_id(id) {
        return Err(Error::InvalidId);
    }
    if id.starts_with("worker-") {
        return find(root, owner, id).await;
    }
    if !uuid(id)
        || id.as_bytes().get(14) != Some(&b'4')
        || !matches!(id.as_bytes().get(19), Some(b'8' | b'9' | b'a' | b'b'))
    {
        return Err(Error::NotFound);
    }
    let key = id.to_owned();
    inspect(root, owner, move |path, parent| child(path, parent, &key)).await
}

pub fn namespaces(saved: &Conversation) -> Result<String, Error> {
    let mut groups = collections::BTreeMap::<&str, Vec<&Value>>::new();
    for entry in saved.journal.extensions.iter().chain(&saved.journal.events) {
        if field(entry, "type")? == "extension" {
            let name = field(entry, "namespace")?;
            let data = entry.get("data").ok_or(Error::InvalidSession)?;
            groups.entry(name).or_default().push(data);
        }
    }
    let text = serde_json::to_string(&groups)?;
    Ok(text)
}

pub fn extension(saved: &mut Conversation, namespace: &str, data: &Value) -> Result<(), Error> {
    if !namespace
        .split_once('.')
        .is_some_and(|(owner, name)| valid_id(owner) && valid_id(name))
    {
        return Err(Error::InvalidSession);
    }
    saved
        .journal
        .events
        .push(json!({"type":"extension","namespace":namespace,"data":data}));
    Ok(())
}

async fn batch(location: Target, saved: &Conversation, create: bool) -> Result<Batch, Error> {
    if !valid_id(&location.id) {
        return Err(Error::InvalidId);
    }
    let journal = &saved.journal;
    let same = journal.target.as_ref() == Some(&location);
    let (start, revision, parent) = if same {
        (
            journal.length,
            journal.revision.clone(),
            journal.tip.clone(),
        )
    } else {
        (0, None, None)
    };
    let mut entries = journal.events.clone();
    let mut adapter = None;
    for (index, item) in saved.history.iter().enumerate().skip(start) {
        let mut entry = match journal.records.get(&index) {
            Some(record) => record.clone(),
            None if item.get("call_id").is_some() => {
                let policy = if let Some(value) = &mut adapter {
                    value
                } else {
                    let loaded = runtime::adapter_policy(None).await?;
                    adapter.insert(loaded)
                };
                let args = vec![item.to_string()];
                runtime::query(policy, "session-entry", args)?
            }
            None => json!({"type":"message"}),
        };
        let provider = item.clone();
        let key = String::from("provider");
        let fields = entry.as_object_mut().ok_or(Error::InvalidSession)?;
        fields.insert(key, provider);
        entries.push(entry);
    }
    let state = json!({"history":[],"cache_key":saved.cache_key,"compaction":saved.compaction,"pending_notices":saved.pending_notices,"omitted":saved.omitted,"notice_starts":saved.notice_starts,"last_input_tokens":saved.last_input_tokens});
    entries.push(json!({"type":"checkpoint","state":state}));
    let source = journal.source.clone();
    Ok(Batch {
        stamp: if same { journal.stamp } else { None },
        create,
        entries,
        location,
        parent,
        revision,
        source,
    })
}

fn encode(mut batch: Batch) -> Result<(String, Vec<u8>), Error> {
    let mut output = Vec::new();
    let mut parent = batch.parent;
    if parent.is_none() {
        batch.entries.insert(0,json!({"type":"pank_session","version":1_u8,"project":batch.location.project,"sourceSessionId":batch.source}));
    }
    for mut entry in batch.entries {
        let id = if parent.is_none() {
            batch.location.id.clone()
        } else {
            identity::create()?
        };
        let timestamp = time::SystemTime::now()
            .duration_since(time::UNIX_EPOCH)?
            .as_millis();
        let fields = entry.as_object_mut().ok_or(Error::InvalidSession)?;
        if matches!(
            fields.get("type").and_then(Value::as_str),
            Some("pank_session" | "request")
        ) {
            let build = json!({
                "version": env!("CARGO_PKG_VERSION"),
                "revision": env!("REVISION"),
            });
            let key = String::from("pank");
            fields.insert(key, build);
        }
        for (name, value) in [
            ("id", json!(id)),
            ("timestamp", json!(timestamp)),
            ("parentId", json!(parent)),
        ] {
            let key = name.to_owned();
            fields.insert(key, value);
        }
        serde_json::to_writer(&mut output, &entry)?;
        output.push(b'\n');
        parent = Some(id);
    }
    let tip = parent.ok_or(Error::InvalidSession)?;
    Ok((tip, output))
}

fn publish(batch: Batch) -> Result<(String, Stamp), Error> {
    let Target { root, project, id } = &batch.location;
    let dir = directory(root, project);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    if !fs::symlink_metadata(&dir)?.is_dir() {
        return Err(Error::InvalidSession);
    }
    let lock = fs::File::open(root)?;
    lock.lock()?;
    let file = dir.join(format!("{id}.jsonl"));
    let mut end = 0;
    if !file.try_exists()? && batch.revision.is_some() {
        return Err(Error::Conflict);
    }
    let exists = file.try_exists()?;
    if exists {
        if batch.create {
            let existing = id.clone();
            let conflict = Error::Exists(existing);
            return Err(conflict);
        }
        let meta = fs::symlink_metadata(&file)?;
        if !meta.is_file() {
            return Err(Error::InvalidSession);
        }
        let current = stamp(&meta);
        if batch.stamp == Some(current) {
            end = meta.len();
        } else {
            let bytes = fs::read(&file)?;
            let log = parse(&bytes, project, id)?;
            if log.head != batch.revision {
                return Err(Error::Conflict);
            }
            end = log.end;
        }
    }
    let (tip, bytes) = encode(batch)?;
    let mut output = fs::OpenOptions::new()
        .append(true)
        .create_new(!exists)
        .mode(0o600)
        .open(&file)?;
    let result = (|| -> io::Result<()> {
        if output.metadata()?.len() != end {
            output.set_len(end)?;
        }
        output.write_all(&bytes)?;
        output.sync_all()?;
        fs::File::open(dir)?.sync_all()
    })();
    if let Err(error) = result {
        if exists {
            output.set_len(end)?;
        } else {
            fs::remove_file(file)?;
        }
        let failure = Error::Io(error);
        return Err(failure);
    }
    let metadata = output.metadata()?;
    let version = stamp(&metadata);
    Ok((tip, version))
}

async fn write(
    location: Target,
    saved: &Conversation,
    create: bool,
) -> Result<(String, Stamp), Error> {
    let pending = batch(location, saved, create).await?;
    tokio::task::spawn_blocking(move || publish(pending)).await?
}

pub async fn create(
    root: &Path,
    project: &str,
    id: &str,
    saved: &Conversation,
) -> Result<(), Error> {
    let location = target(root, project, id);
    write(location, saved, true).await?;
    Ok(())
}

pub async fn save(root: &Path, project: &str, id: &str, saved: &Conversation) -> Result<(), Error> {
    let location = target(root, project, id);
    write(location, saved, false).await?;
    Ok(())
}

pub async fn complete(saved: &mut Conversation) -> Result<(), Error> {
    let journal = &mut saved.journal;
    if let Some(pending) = &mut journal.pending {
        let result = (&mut pending.task).await;
        let length = pending.length;
        let events = pending.events;
        journal.pending = None;
        let (tip, version) = result??;
        journal.stamp = Some(version);
        let revision = tip.clone();
        journal.revision = Some(revision);
        journal.tip = Some(tip);
        journal.length = length;
        for event in journal.events.drain(..events) {
            if event.get("type").and_then(Value::as_str) == Some("extension") {
                journal.extensions.push(event);
            }
        }
    }
    Ok(())
}

pub async fn flush(saved: &mut Conversation, create: bool) -> Result<(), Error> {
    complete(saved).await?;
    if let Some(location) = saved.journal.target.clone()
        && !crate::config::options().no_session
    {
        let batch = batch(location, saved, create).await?;
        let task = tokio::task::spawn_blocking(move || publish(batch));
        saved.journal.pending = Some(Pending {
            task,
            length: saved.history.len(),
            events: saved.journal.events.len(),
        });
        complete(saved).await?;
    }
    Ok(())
}
