use crate::{digest, hooks, modules::Extension, requests::Files};
use std::{
    io,
    path::{Path, PathBuf},
};
use tokio::{fs, io::AsyncReadExt as _};

const LIMIT: usize = 0x0001_0000;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Scope {
    All,
    File(PathBuf),
    Project,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Profile {
    pub agents_md: Option<Scope>,
    pub prompt: String,
}

#[derive(Debug, Default, Eq, PartialEq)]
pub struct Snapshot {
    pub digests: Files,
    pub files: Vec<PathBuf>,
    pub prompt: String,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Config(#[from] std::env::VarError),
    #[error("{0}: {1}")]
    File(PathBuf, io::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("Instructions exceed 65536 bytes: {0}")]
    Limit(PathBuf),
    #[error("instructions.scm: {0}")]
    Policy(&'static str),
}

pub async fn load(profile: &Profile, policy: &Path) -> Result<Snapshot, Error> {
    let cwd = std::env::current_dir()?;
    let mut snapshot = load_in(profile, policy, &cwd).await?;
    for addition in &crate::config::options().append_system_prompt {
        if addition.trim().is_empty() {
            let error = Error::Policy("expected nonempty --append-system-prompt");
            return Err(error);
        }
        if !snapshot.prompt.is_empty() {
            snapshot.prompt.push_str("\n\n");
        }
        snapshot.prompt.push_str(addition);
    }
    Ok(snapshot)
}

pub async fn load_in(profile: &Profile, policy: &Path, cwd: &Path) -> Result<Snapshot, Error> {
    let mut snapshot = match &profile.agents_md {
        None => Snapshot::default(),
        Some(Scope::File(file)) => {
            let path = cwd.join(file);
            let text = read(&path).await.map_err(|error| {
                let source = path.clone();
                Error::File(source, error)
            })?;
            let mut selected = Snapshot::default();
            append(&mut selected, path, &text)?;
            selected
        }
        Some(scope) => {
            let (home, codex) = crate::config::instruction_roots()?;
            let selected = scope.clone();
            discover(selected, &home, &codex, cwd, policy).await?
        }
    };
    snapshot.prompt.insert_str(0, &profile.prompt);
    Ok(snapshot)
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
        let error = io::Error::other("expected a regular file");
        return Err(error);
    }
    let mut text = String::new();
    let file = fs::File::open(path).await?;
    let bound = u64::try_from(LIMIT + 1).map_err(io::Error::other)?;
    file.take(bound).read_to_string(&mut text).await?;
    Ok(text)
}

pub async fn cli_prompt(value: &str) -> Result<String, Error> {
    if value.is_empty() || value.contains('\n') || value.len() > LIMIT {
        let literal = value.to_owned();
        return Ok(literal);
    }
    let path = PathBuf::from(value);
    let explicit = ["/", "./", "../"]
        .iter()
        .any(|prefix| value.starts_with(prefix));
    if !explicit && (value.len() > 255 || !fs::try_exists(&path).await?) {
        let literal = value.to_owned();
        return Ok(literal);
    }
    let text = read(&path).await.map_err(|error| {
        let file = path.clone();
        Error::File(file, error)
    })?;
    if text.len() > LIMIT {
        let error = Error::Limit(path);
        return Err(error);
    }
    Ok(text)
}

async fn first(snapshot: &mut Snapshot, directories: &[PathBuf]) -> Result<(), Error> {
    'search: for directory in directories {
        for name in ["AGENTS.override.md", "AGENTS.md"] {
            let path = directory.join(name);
            let text = match read(&path).await {
                Ok(text) => text,
                Err(error) => {
                    if error.kind() == io::ErrorKind::NotFound {
                        continue;
                    }
                    let failure = Error::File(path, error);
                    return Err(failure);
                }
            };
            if text.len() > LIMIT {
                let failure = Error::Limit(path);
                return Err(failure);
            }
            if text.trim().is_empty() {
                continue;
            }
            append(snapshot, path, &text)?;
            break 'search;
        }
    }
    Ok(())
}

fn append(snapshot: &mut Snapshot, path: PathBuf, text: &str) -> Result<(), Error> {
    let header = if snapshot.files.is_empty() {
        "\n\nWorkspace instructions, in order. More specific instructions below take precedence:\n"
    } else {
        "\n\n---\n\n"
    };
    snapshot.prompt.push_str(header);
    let body = text.trim();
    snapshot.prompt.push_str(body);
    if snapshot.prompt.len() > LIMIT {
        let failure = Error::Limit(path);
        return Err(failure);
    }
    let source = path.display().to_string();
    let fingerprint = digest::text(body);
    snapshot.digests.insert(source, fingerprint);
    snapshot.files.push(path);
    Ok(())
}

pub async fn discover(
    scope: Scope,
    home: &Path,
    codex: &Path,
    cwd: &Path,
    policy: &Path,
) -> Result<Snapshot, Error> {
    let absent = Error::Policy("expected an order string");
    let file = Some(policy);
    let order = hooks::policy(file, Extension::Instructions, "instruction-order", &[])
        .await
        .map_err(Error::Policy)?
        .ok_or(absent)?;
    let Some((global, project)) = order.trim().split_once('\n') else {
        {
            let failure = Error::Policy("expected global and project lines");
            return Err(failure);
        };
    };
    let missing_global = Error::Policy("missing global order");
    let global = global.strip_prefix("global:").ok_or(missing_global)?;
    let missing_project = Error::Policy("missing project order");
    let project = project.strip_prefix("project:").ok_or(missing_project)?;
    let mut roots = Vec::new();
    for source in global.split(',') {
        roots.push(match source.trim() {
            "pank" => home.join(".config/pank"),
            "home-pank" => home.join(".pank"),
            "codex" => codex.to_path_buf(),
            _ => {
                let failure = Error::Policy("unknown global source");
                return Err(failure);
            }
        });
    }
    let names = project.split(',').map(str::trim).collect::<Vec<_>>();
    if names
        .iter()
        .any(|name| !matches!(*name, ".pank" | ".codex" | "."))
    {
        {
            let failure = Error::Policy("unknown project source");
            return Err(failure);
        };
    }
    let mut snapshot = Snapshot::default();
    if scope == Scope::All {
        first(&mut snapshot, &roots).await?;
    }
    // Never inherit instructions from shared ancestors like /tmp or /.
    let mut ancestors = Vec::new();
    let mut bounded = cwd.starts_with(home);
    for dir in cwd.ancestors() {
        if dir == home || dir.parent().is_none() {
            break;
        }
        ancestors.push(dir);
        let marker = dir.join(".git");
        if !bounded
            && fs::try_exists(&marker)
                .await
                .map_err(|error| Error::File(marker, error))?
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
