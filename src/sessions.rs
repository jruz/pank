use std::{io, path, sync::atomic, time};

use tokio::{fs, io::AsyncWriteExt as _};

static TEMP_ID: atomic::AtomicU64 = atomic::AtomicU64::new(0);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Invalid session id")]
    InvalidId,
    #[error("Invalid session metadata")]
    InvalidSession,
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("No saved conversation in this project")]
    NotFound,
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

fn working_history(mut session: serde_json::Value) -> Result<Vec<serde_json::Value>, Error> {
    let object = session.as_object_mut().ok_or(Error::InvalidSession)?;
    let Some(serde_json::Value::Array(history)) = object.remove("history") else {
        return Err(Error::InvalidSession);
    };
    let omitted = match object.remove("omitted") {
        None => Vec::new(),
        Some(serde_json::Value::Array(turns)) => turns
            .iter()
            .map(|turn| turn.as_u64().ok_or(Error::InvalidSession))
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err(Error::InvalidSession),
    };
    let mut turn = 0;
    let visible = history
        .into_iter()
        .filter(|item| {
            if item.get("role").and_then(serde_json::Value::as_str) == Some("user") {
                turn += 1;
            }
            !omitted.contains(&turn)
        })
        .collect();
    Ok(visible)
}

#[tracing::instrument(skip_all)]
pub async fn resume(root: &path::Path, project: &str) -> Result<Vec<serde_json::Value>, Error> {
    let mut latest: Option<(time::SystemTime, path::PathBuf, serde_json::Value)> = None;
    for file in candidates(root).await? {
        let bytes = fs::read(&file).await?;
        let session: serde_json::Value = serde_json::from_slice(&bytes)?;
        let saved_project = session
            .get("project")
            .and_then(serde_json::Value::as_str)
            .ok_or(Error::InvalidSession)?;
        if saved_project != project {
            continue;
        }
        let modified = fs::metadata(&file).await?.modified()?;
        if latest
            .as_ref()
            .is_none_or(|(date, name, _)| (&modified, &file) > (date, name))
        {
            latest = Some((modified, file, session));
        }
    }
    let (_, _, session) = latest.ok_or(Error::NotFound)?;
    working_history(session)
}

async fn write_private(mut output: fs::File, bytes: &[u8]) -> Result<(), Error> {
    output.write_all(bytes).await?;
    output.sync_all().await?;
    Ok(())
}

#[tracing::instrument(skip_all)]
pub async fn save(
    root: &path::Path,
    project: &str,
    id: &str,
    history: &[serde_json::Value],
) -> Result<(), Error> {
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return Err(Error::InvalidId);
    }
    let bytes = serde_json::to_vec(&serde_json::json!({
        "project": project, "history": history, "omitted": []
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
        fs::rename(&temporary, &destination).await?;
        fs::File::open(&directory).await?.sync_all().await?;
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
