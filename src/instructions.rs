use crate::hooks;
use std::{
    io,
    path::{Path, PathBuf},
};
use tokio::{fs, io::AsyncReadExt as _};

pub const BUNDLED: &str = include_str!("../extensions/instructions.scm");
const LIMIT: usize = 0x0001_0000;

#[derive(Debug, Default, Eq, PartialEq)]
pub struct Snapshot {
    pub files: Vec<PathBuf>,
    pub prompt: String,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}: {1}")]
    File(PathBuf, io::Error),
    #[error("Instructions exceed 65536 bytes: {0}")]
    Limit(PathBuf),
    #[error("instructions.scm: {0}")]
    Policy(&'static str),
}

#[must_use]
pub fn report(snapshot: &Snapshot) -> String {
    if snapshot.files.is_empty() {
        return "No instruction files loaded.".to_owned();
    }
    let names = snapshot
        .files
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join("\n");
    format!("Instructions (lowest to highest priority):\n{names}")
}

async fn read(path: &Path) -> io::Result<String> {
    let metadata = fs::metadata(path).await?;
    if !metadata.is_file() {
        return Err(io::Error::other("expected a regular file"));
    }
    let mut text = String::new();
    let file = fs::File::open(path).await?;
    let bound = u64::try_from(LIMIT + 1).map_err(io::Error::other)?;
    file.take(bound).read_to_string(&mut text).await?;
    Ok(text)
}

async fn first(snapshot: &mut Snapshot, directories: &[PathBuf]) -> Result<(), Error> {
    for directory in directories {
        for name in ["AGENTS.override.md", "AGENTS.md"] {
            let path = directory.join(name);
            let text = match read(&path).await {
                Ok(text) => text,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(Error::File(path, error)),
            };
            if text.len() > LIMIT {
                return Err(Error::Limit(path));
            }
            if text.trim().is_empty() {
                continue;
            }
            let header = if snapshot.files.is_empty() {
                "\n\nWorkspace instructions, in order. More specific instructions below take precedence:\n"
            } else {
                "\n\n---\n\n"
            };
            snapshot.prompt.push_str(header);
            snapshot.prompt.push_str(text.trim());
            if snapshot.prompt.len() > LIMIT {
                return Err(Error::Limit(path));
            }
            snapshot.files.push(path);
            return Ok(());
        }
    }
    Ok(())
}

pub async fn discover(
    home: &Path,
    codex: &Path,
    cwd: &Path,
    policy: &Path,
) -> Result<Snapshot, Error> {
    let order = hooks::invoke(policy, BUNDLED, "instruction-order", &[])
        .await
        .map_err(Error::Policy)?
        .ok_or(Error::Policy("expected an order string"))?;
    let Some((global, project)) = order.trim().split_once('\n') else {
        return Err(Error::Policy("expected global and project lines"));
    };
    let global = global
        .strip_prefix("global:")
        .ok_or(Error::Policy("missing global order"))?;
    let project = project
        .strip_prefix("project:")
        .ok_or(Error::Policy("missing project order"))?;
    let mut roots = Vec::new();
    for source in global.split(',') {
        roots.push(match source.trim() {
            "pank" => home.join(".config/pank"),
            "home-pank" => home.join(".pank"),
            "codex" => codex.to_path_buf(),
            _ => return Err(Error::Policy("unknown global source")),
        });
    }
    let names = project.split(',').map(str::trim).collect::<Vec<_>>();
    if names
        .iter()
        .any(|name| !matches!(*name, ".pank" | ".codex" | "."))
    {
        return Err(Error::Policy("unknown project source"));
    }
    let mut snapshot = Snapshot::default();
    first(&mut snapshot, &roots).await?;
    // Never inherit instructions from shared ancestors like /tmp or /.
    let mut ancestors = Vec::new();
    let mut bounded = cwd.starts_with(home);
    for dir in cwd.ancestors() {
        if dir == home || dir.parent().is_none() {
            break;
        }
        ancestors.push(dir);
        if !bounded
            && fs::try_exists(dir.join(".git"))
                .await
                .map_err(|error| Error::File(dir.to_path_buf(), error))?
        {
            bounded = true;
            break;
        }
    }
    if !bounded {
        ancestors.truncate(1);
    }
    for dir in ancestors.into_iter().rev() {
        let directories = names
            .iter()
            .map(|name| {
                if *name == "." {
                    dir.to_path_buf()
                } else {
                    dir.join(name)
                }
            })
            .collect::<Vec<_>>();
        first(&mut snapshot, &directories).await?;
    }
    Ok(snapshot)
}
