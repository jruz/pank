use crate::context::{self, Conversation};
use std::{io, path, sync::atomic};

use tokio::{fs, io::AsyncWriteExt as _};

static TEMP_ID: atomic::AtomicU64 = atomic::AtomicU64::new(0);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Session checkpoint already exists: {0}")]
    Exists(String),
    #[error("Invalid session id")]
    InvalidId,
    #[error("Invalid session metadata")]
    InvalidSession,
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Join(#[from] tokio::task::JoinError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("No saved conversation in this project")]
    NotFound,
    #[error("{0}; removing the failed checkpoint also failed: {1}")]
    Rollback(Box<Self>, Box<Self>),
}

enum Publication {
    Create,
    Replace,
}

async fn candidates(root: &path::Path) -> Result<Vec<path::PathBuf>, Error> {
    if !fs::try_exists(root).await? {
        return Err(Error::NotFound);
    }
    let mut directories = vec![root.to_path_buf()];
    let mut files = Vec::new();
    while let Some(directory) = directories.pop() {
        let mut entries = fs::read_dir(&directory).await?;
        while let Some(entry) = entries.next_entry().await? {
            let kind = entry.file_type().await?;
            let file = entry.path();
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                if directory == root {
                    directories.push(file);
                }
                continue;
            }
            if file.extension().is_some_and(|ext| ext == "json") {
                files.push(file);
            }
        }
    }
    Ok(files)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

// List only native checkpoints with stable, unambiguous ids. Unqualified
// /resume also understands older project layouts.
pub async fn list(root: &path::Path, project: &str) -> Result<String, Error> {
    let reading = read_lock(root).await?;
    let result = list_locked(root, project).await;
    drop(reading);
    result
}

async fn list_locked(root: &path::Path, project: &str) -> Result<String, Error> {
    let mut entries = Vec::new();
    let native = root.join("rust");
    for file in candidates(root).await? {
        let directory = native.as_path();
        if file.parent() != Some(directory) {
            continue;
        }
        let Some(id) = file
            .file_stem()
            .and_then(std::ffi::OsStr::to_str)
            .filter(|id| valid_id(id))
        else {
            continue;
        };
        let bytes = fs::read(&file).await?;
        let session: serde_json::Value = serde_json::from_slice(&bytes)?;
        if session.get("project").and_then(serde_json::Value::as_str) != Some(project) {
            continue;
        }
        let saved = decode(session)?;
        let count = context::turns(&saved);
        let date = fs::metadata(&file).await?.modified()?;
        let unit = if count == 1 { "turn" } else { "turns" };
        entries.push((date, format!("/resume {id}  ({count} {unit})")));
    }
    if entries.is_empty() {
        return Err(Error::NotFound);
    }
    entries.sort_unstable();
    let lines = entries
        .into_iter()
        .rev()
        .take(10)
        .map(|(_, line)| line)
        .collect::<Vec<_>>();
    let report = lines.join("\n");
    Ok(report)
}

pub async fn resume(root: &path::Path, project: &str) -> Result<Conversation, Error> {
    load(root, project, "").await
}

#[tracing::instrument(skip_all)]
pub async fn load(root: &path::Path, project: &str, id: &str) -> Result<Conversation, Error> {
    if !valid_id(id) && !id.is_empty() {
        return Err(Error::InvalidId);
    }
    let reading = read_lock(root).await?;
    let result = load_locked(root, project, id).await;
    drop(reading);
    result
}

async fn load_locked(root: &path::Path, project: &str, id: &str) -> Result<Conversation, Error> {
    let target = root.join("rust").join(format!("{id}.json"));
    let mut ordered = Vec::new();
    for file in candidates(root).await? {
        if !id.is_empty() && file != target {
            continue;
        }
        let modified = fs::metadata(&file).await?.modified()?;
        ordered.push((modified, file));
    }
    ordered.sort_unstable();
    for (_, file) in ordered.into_iter().rev() {
        let bytes = fs::read(&file).await?;
        let session: serde_json::Value = serde_json::from_slice(&bytes)?;
        let saved_project = session
            .get("project")
            .and_then(serde_json::Value::as_str)
            .ok_or(Error::InvalidSession)?;
        if saved_project != project {
            continue;
        }
        let mut conversation = decode(session)?;
        if file.parent() == target.parent() && !conversation.history.is_empty() {
            conversation.saved_id = file
                .file_stem()
                .and_then(std::ffi::OsStr::to_str)
                .filter(|name| valid_id(name))
                .map(str::to_owned);
        }
        return Ok(conversation);
    }
    Err(Error::NotFound)
}

fn decode(session: serde_json::Value) -> Result<Conversation, Error> {
    let Ok(saved) = serde_json::from_value::<Conversation>(session) else {
        return Err(Error::InvalidSession);
    };
    if saved.omitted.contains(&0)
        || saved
            .omitted
            .last()
            .is_some_and(|last| *last > context::turns(&saved))
    {
        return Err(Error::InvalidSession);
    }
    Ok(saved)
}

async fn sync_directory(directory: &path::Path) -> Result<(), Error> {
    fs::File::open(directory).await?.sync_all().await?;
    Ok(())
}

async fn write_private(mut output: fs::File, bytes: &[u8]) -> Result<(), Error> {
    output.write_all(bytes).await?;
    output.sync_all().await?;
    Ok(())
}

#[tracing::instrument(skip_all)]
pub async fn create(
    root: &path::Path,
    project: &str,
    id: &str,
    conversation: &Conversation,
) -> Result<(), Error> {
    write(root, project, id, conversation, Publication::Create).await
}

async fn remove_checkpoint(destination: &path::Path) -> Result<(), Error> {
    if fs::try_exists(destination).await? {
        fs::remove_file(destination).await?;
    }
    Ok(())
}

#[tracing::instrument(skip_all)]
pub async fn save(
    root: &path::Path,
    project: &str,
    id: &str,
    conversation: &Conversation,
) -> Result<(), Error> {
    write(root, project, id, conversation, Publication::Replace).await
}

async fn read_lock(root: &path::Path) -> Result<std::fs::File, Error> {
    if !fs::try_exists(root).await? {
        return Err(Error::NotFound);
    }
    let directory = root.to_path_buf();
    lock(directory).await
}

async fn lock(root: path::PathBuf) -> Result<std::fs::File, Error> {
    tokio::task::spawn_blocking(move || {
        let directory = std::fs::File::open(root)?;
        directory.lock()?;
        Ok(directory)
    })
    .await?
}

async fn write(
    root: &path::Path,
    project: &str,
    id: &str,
    conversation: &Conversation,
    publication: Publication,
) -> Result<(), Error> {
    if !valid_id(id) {
        return Err(Error::InvalidId);
    }
    let bytes = serde_json::to_vec(&serde_json::json!({
        "project": project,
        "last_input_tokens": conversation.last_input_tokens,
        "cache_key": conversation.cache_key,
        "history": conversation.history,
        "notice_starts": conversation.notice_starts,
        "omitted": conversation.omitted,
        "pending_notices": conversation.pending_notices,
    }))?;
    let directory = root.join("rust");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&directory)
        .await?;
    let serial = TEMP_ID.fetch_add(1, atomic::Ordering::Relaxed);
    let temporary = directory.join(format!(".{id}-{}-{serial}.tmp", std::process::id()));
    let destination = directory.join(format!("{id}.json"));
    let output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)
        .await?;
    let result = async {
        write_private(output, &bytes).await?;
        let directory_root = root.to_path_buf();
        let publication_lock = lock(directory_root).await?;
        match publication {
            Publication::Create => {
                match fs::hard_link(&temporary, &destination).await {
                    Ok(()) => (),
                    Err(error) => {
                        let failure = if error.kind() == io::ErrorKind::AlreadyExists {
                            let existing = id.to_owned();
                            Error::Exists(existing)
                        } else {
                            Error::Io(error)
                        };
                        return Err(failure);
                    }
                }
                let published = async {
                    fs::remove_file(&temporary).await?;
                    sync_directory(&directory).await
                }
                .await;
                if let Err(error) = published {
                    return match remove_checkpoint(&destination).await {
                        Ok(()) => Err(error),
                        Err(cleanup) => {
                            let original = Box::new(error);
                            let rollback = Box::new(cleanup);
                            let failure = Error::Rollback(original, rollback);
                            Err(failure)
                        }
                    };
                }
            }
            Publication::Replace => {
                fs::rename(&temporary, &destination).await?;
                sync_directory(&directory).await?;
            }
        }
        drop(publication_lock);
        Ok(())
    }
    .await;
    if let Err(error) = result {
        if fs::try_exists(&temporary).await? {
            fs::remove_file(&temporary).await?;
        }
        return Err(error);
    }
    Ok(())
}
