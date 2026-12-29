use crate::digest;
use futures_util::{StreamExt as _, stream};
use serde_json::Value;
use std::{io, path::Path, process::Stdio, time::Duration};
use tokio::{process::Command, time};

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("HEAD changed during observation")]
    Changed,
    #[error("Invalid Git revision: {0}")]
    Encoding(#[from] std::str::Utf8Error),
    #[error("Git {operation} failed ({status})")]
    Git {
        operation: &'static str,
        status: std::process::ExitStatus,
    },
    #[error("Cannot run Git: {0}")]
    Io(#[from] io::Error),
    #[error("Git observation timed out")]
    Timeout(#[from] time::error::Elapsed),
}

#[derive(Clone, serde::Serialize)]
#[serde(untagged)]
pub enum Observation {
    Observed(Revision),
    Unavailable { reason: String },
}

#[derive(Clone, serde::Serialize)]
pub struct Revision {
    head: String,
    staged: String,
}

async fn git(directory: &Path, operation: &'static str, args: &[&str]) -> Result<Vec<u8>, Error> {
    let stdin = Stdio::null();
    let output = Command::new("git")
        .current_dir(directory)
        .args([
            "--no-optional-locks",
            "--no-lazy-fetch",
            "-c",
            "core.fsmonitor=false",
        ])
        .arg(operation)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(stdin)
        .kill_on_drop(true)
        .output()
        .await?;
    if !output.status.success() {
        let error = Error::Git {
            operation,
            status: output.status,
        };
        return Err(error);
    }
    Ok(output.stdout)
}

async fn read(directory: &Path) -> Result<Revision, Error> {
    let resolve = ["--verify", "HEAD^{commit}"];
    let before = git(directory, "rev-parse", &resolve).await?;
    let revision = std::str::from_utf8(&before)?;
    let head = revision.trim().to_owned();
    let changes = git(
        directory,
        "diff-index",
        &[
            "--cached",
            "--raw",
            "-z",
            "--no-abbrev",
            "--no-renames",
            "--no-ext-diff",
            "--ignore-submodules=none",
            &head,
            "--",
            ":/",
        ],
    )
    .await?;
    if git(directory, "rev-parse", &resolve).await? != before {
        return Err(Error::Changed);
    }
    let fingerprint = digest::extend_bytes(digest::SEED, &changes);
    let staged = digest::hex(fingerprint);
    Ok(Revision { head, staged })
}

async fn observe(directory: &Path) -> Result<Revision, Error> {
    let timeout = Duration::from_secs(2);
    let observation = read(directory);
    time::timeout(timeout, observation).await?
}

pub async fn capture(workspace: Option<&Path>) -> Option<Observation> {
    let directory = workspace?;
    let observation = match observe(directory).await {
        Ok(revision) => Observation::Observed(revision),
        Err(error) => Observation::Unavailable {
            reason: error.to_string(),
        },
    };
    Some(observation)
}

async fn refresh(row: &mut Value) {
    let Some(cwd) = row.get("cwd").and_then(Value::as_str) else {
        return;
    };
    if row.pointer("/revision/head").is_none() {
        return;
    }
    let directory = Path::new(cwd);
    match observe(directory).await {
        Ok(revision) => {
            let observed = serde_json::json!(revision);
            let matches = row.get("revision") == Some(&observed);
            row["matches"] = Value::Bool(matches);
        }
        Err(error) => {
            let reason = error.to_string();
            row["unavailable"] = Value::String(reason);
        }
    }
}

pub async fn refresh_all(rows: &mut [Value]) {
    let entries = rows.iter_mut();
    stream::iter(entries).for_each_concurrent(4, refresh).await;
}
