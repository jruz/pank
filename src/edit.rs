use std::{
    fs,
    io::{self, Read as _, Write as _},
    os::unix::fs::{MetadataExt as _, OpenOptionsExt as _},
    path, process,
    sync::atomic,
};

static SERIAL: atomic::AtomicU64 = atomic::AtomicU64::new(0);
const LIMIT: usize = 0x0010_0000;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    edits: Vec<Replacement>,
    path: path::PathBuf,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Replacement {
    new: String,
    old: String,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Strategy {
    Exact,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Edit {0} matches multiple locations; include more context")]
    Ambiguous(usize),
    #[error("File changed during editing; read it again")]
    Changed,
    #[error("Expected 1 to 64 edits")]
    Count,
    #[error("Edit {0} needs nonempty old text")]
    Empty(usize),
    #[error(transparent)]
    Integer(#[from] std::num::TryFromIntError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("Input and result must each fit in 1048576 bytes")]
    Limit,
    #[error("Edit {0} did not match the original file")]
    Missing(usize),
    #[error("Expected a regular file with one hard link")]
    NotFile,
    #[error("Edits overlap in the original file")]
    Overlap,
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
        if result.len() + unchanged.len() + new.len() > LIMIT {
            return Err(Error::Limit);
        }
        result.push_str(unchanged);
        result.push_str(new);
        cursor = end;
    }
    let tail = original.get(cursor..).ok_or(Error::Overlap)?;
    if result.len() + tail.len() > LIMIT {
        return Err(Error::Limit);
    }
    result.push_str(tail);
    Ok(result)
}

fn read(path: &path::Path) -> Result<(fs::File, String), Error> {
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
    let bound = u64::try_from(LIMIT + 1)?;
    (&file).take(bound).read_to_string(&mut text)?;
    if text.len() > LIMIT {
        return Err(Error::Limit);
    }
    Ok((file, text))
}

pub fn apply(edit: &Edit) -> Result<String, Error> {
    apply_in(edit, None)
}

pub fn apply_in(edit: &Edit, cwd: Option<&path::Path>) -> Result<String, Error> {
    let count = edit.edits.len();
    if !(1..=64).contains(&count) {
        return Err(Error::Count);
    }
    let path = match cwd {
        Some(base) => {
            let target = base.join(&edit.path);
            fs::canonicalize(target)?
        }
        None => fs::canonicalize(&edit.path)?,
    };
    let (file, original) = read(&path)?;
    let result = replace(&original, &edit.edits)?;
    if result == original {
        let unchanged = "No changes".to_owned();
        return Ok(unchanged);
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
        let (_, current) = read(&path)?;
        if original != current || metadata.ino() != fs::metadata(&path)?.ino() {
            return Err(Error::Changed);
        }
        fs::rename(&temp, &path)?;
        Ok(())
    };
    if let Err(error) = publish() {
        fs::remove_file(temp)?;
        return Err(error);
    }
    Ok(format!("Applied {count} edits"))
}
