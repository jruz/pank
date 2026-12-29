use crate::{diff, hashline};
use pank_gleam::contracts::chat::EditLine;
use std::{
    fs,
    io::{self, Read as _, Write as _},
    os::unix::fs::{MetadataExt as _, OpenOptionsExt as _},
    path, process,
    sync::atomic,
};

const MAX_BATCH: usize = 64;
static SERIAL: atomic::AtomicU64 = atomic::AtomicU64::new(0);

pub struct Applied {
    pub lines: Vec<EditLine>,
    pub summary: String,
}

#[derive(Clone, Copy)]
pub struct BatchLimit(usize);

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch<T> {
    edits: Vec<T>,
    path: path::PathBuf,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Replacement {
    new: String,
    old: String,
}

pub struct Edit {
    changes: Changes,
    path: path::PathBuf,
}

enum Changes {
    Exact(Vec<Replacement>),
    Hashline(Vec<hashline::Change>),
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    Ast,
    Exact,
    Hashline,
    Patch,
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    #[serde(deserialize_with = "batch_limit")]
    pub limit: BatchLimit,
    pub method: Method,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, clap::ValueEnum, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Strategy {
    All,
    Exact,
    Hashline,
    Patch,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Edit {0} matches multiple locations; include more context")]
    Ambiguous(usize),
    #[error("File changed during editing; read it again")]
    Changed,
    #[error("Expected 1 to {0} edits")]
    Count(usize),
    #[error("Edit {0} needs nonempty old text")]
    Empty(usize),
    #[error(transparent)]
    Hashline(#[from] hashline::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("Edit {0} did not match the original file")]
    Missing(usize),
    #[error("Expected a regular file with one hard link")]
    NotFile,
    #[error("Edits overlap in the original file")]
    Overlap,
    #[error("Source exceeds the structural edit limit")]
    TooLarge,
}

pub fn parse_exact(input: &str) -> Result<Edit, serde_json::Error> {
    let batch: Batch<Replacement> = serde_json::from_str(input)?;
    let changes = Changes::Exact(batch.edits);
    Ok(Edit {
        changes,
        path: batch.path,
    })
}

pub fn parse_hashline(input: &str) -> Result<Edit, serde_json::Error> {
    let batch: Batch<hashline::Change> = serde_json::from_str(input)?;
    let changes = Changes::Hashline(batch.edits);
    Ok(Edit {
        changes,
        path: batch.path,
    })
}

fn batch_limit<'de, D>(input: D) -> Result<BatchLimit, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let count = <usize as serde::Deserialize>::deserialize(input)?;
    if !(1..=MAX_BATCH).contains(&count) {
        let error = serde::de::Error::custom("Expected edit batch limit from 1 to 64");
        return Err(error);
    }
    let limit = BatchLimit(count);
    Ok(limit)
}

fn replace(original: &str, edits: &[Replacement]) -> Result<String, Error> {
    let mut spans = Vec::new();
    for (index, edit) in edits.iter().enumerate() {
        let number = index + 1;
        if edit.old.is_empty() {
            let error = Error::Empty(number);
            return Err(error);
        }
        let Some(start) = original.find(&edit.old) else {
            let error = Error::Missing(number);
            return Err(error);
        };
        if original.rfind(&edit.old) != Some(start) {
            let error = Error::Ambiguous(number);
            return Err(error);
        }
        let end = start + edit.old.len();
        spans.push((start, end, &edit.new));
    }
    spans.sort_unstable_by_key(|span| span.0);
    let mut result = String::new();
    let mut cursor = 0;
    for (start, end, new) in spans {
        let unchanged = original.get(cursor..start).ok_or(Error::Overlap)?;
        result.push_str(unchanged);
        result.push_str(new);
        cursor = end;
    }
    let tail = original.get(cursor..).ok_or(Error::Overlap)?;
    result.push_str(tail);
    Ok(result)
}

pub fn read(path: &path::Path) -> Result<(fs::File, String), Error> {
    read_bounded(path, usize::MAX)
}

pub fn read_bounded(path: &path::Path, maximum: usize) -> Result<(fs::File, String), Error> {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(nix::libc::O_NONBLOCK | nix::libc::O_NOFOLLOW)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(Error::NotFile);
    }
    let mut text = String::new();
    let size = maximum.saturating_add(1);
    let probe = u64::try_from(size).map_err(io::Error::other)?;
    (&file).take(probe).read_to_string(&mut text)?;
    if text.len() > maximum {
        return Err(Error::TooLarge);
    }
    Ok((file, text))
}

pub fn apply_in(
    edit: &Edit,
    cwd: Option<&path::Path>,
    limit: BatchLimit,
) -> Result<Applied, Error> {
    let count = match &edit.changes {
        Changes::Exact(edits) => edits.len(),
        Changes::Hashline(edits) => edits.len(),
    };
    validate_count(limit, count)?;
    let path = match cwd {
        Some(base) => {
            let target = base.join(&edit.path);
            fs::canonicalize(target)?
        }
        None => fs::canonicalize(&edit.path)?,
    };
    let (file, original) = read(&path)?;
    let (result, anchors) = match &edit.changes {
        Changes::Exact(edits) => (replace(&original, edits)?, String::new()),
        Changes::Hashline(edits) => hashline::apply(&original, edits)?,
    };
    let mut applied = publish(&path, &file, &original, &result, count)?;
    if result != original {
        applied.summary.push_str(&anchors);
    }
    Ok(applied)
}

pub fn publish(
    path: &path::Path,
    file: &fs::File,
    original: &str,
    result: &str,
    count: usize,
) -> Result<Applied, Error> {
    if result == original {
        let unchanged = "No changes".to_owned();
        return Ok(Applied {
            summary: unchanged,
            lines: Vec::new(),
        });
    }
    let serial = SERIAL.fetch_add(1, atomic::Ordering::Relaxed);
    let pid = process::id();
    let name = format!(".pank-edit-{pid}-{serial}");
    let temp = path.with_file_name(name);
    let mut output = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&temp)?;
    let mut publish = || -> Result<(), Error> {
        let data = result.as_bytes();
        output.write_all(data)?;
        let metadata = file.metadata()?;
        let permissions = metadata.permissions();
        output.set_permissions(permissions)?;
        output.sync_all()?;
        let (_, current) = read(path)?;
        if original != current || metadata.ino() != fs::metadata(path)?.ino() {
            return Err(Error::Changed);
        }
        fs::rename(&temp, path)?;
        Ok(())
    };
    if let Err(error) = publish() {
        fs::remove_file(temp)?;
        return Err(error);
    }
    let mut lines = Vec::new();
    diff::changes(&mut lines, original, result);
    Ok(Applied {
        summary: format!("Applied {count} edits"),
        lines,
    })
}

pub fn validate_count(BatchLimit(maximum): BatchLimit, count: usize) -> Result<(), Error> {
    if !(1..=maximum).contains(&count) {
        let error = Error::Count(maximum);
        return Err(error);
    }
    Ok(())
}
