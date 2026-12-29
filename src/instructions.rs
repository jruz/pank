use crate::{
    config, digest,
    instruction_files::{ancestors, evaluate},
    local_text::read,
    requests::Files,
    skills,
};
use pank_gleam::contracts::instructions::{Reply, Request};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};
use tokio::fs;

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
    pub skills: skills::Selection,
}

#[derive(Debug, Default, Eq, PartialEq)]
pub struct Snapshot {
    pub digests: Files,
    pub files: Vec<PathBuf>,
    pub hashes: Files,
    pub prompt: String,
    pub skills: Vec<skills::Source>,
}

#[derive(serde::Deserialize)]
struct Grants {
    global: BTreeMap<String, GlobalDirectory>,
    project: BTreeMap<String, PathBuf>,
}

#[derive(serde::Deserialize)]
struct GlobalDirectory {
    directory: PathBuf,
    variable: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Config(#[from] std::env::VarError),
    #[error("{0}: {1}")]
    File(PathBuf, io::Error),
    #[error("Invalid bundled instruction grants: {0}")]
    Grants(#[from] serde_json::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("instructions.gleam: {0}")]
    Policy(String),
    #[error(transparent)]
    Skills(#[from] skills::Error),
}

pub async fn load(profile: &Profile, policy: &Path) -> Result<Snapshot, Error> {
    let cwd = std::env::current_dir()?;
    let mut snapshot = load_in(profile, policy, &cwd).await?;
    let options = crate::config::options();
    let hashes = options.prompt_files.clone();
    snapshot.hashes.extend(hashes);
    for addition in &options.append_system_prompt {
        if addition.trim().is_empty() {
            let reason = "expected nonempty --append-system-prompt".into();
            let error = Error::Policy(reason);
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
            append(&mut selected, path, &text);
            selected
        }
        Some(scope) => {
            let home = config::home()?;
            let selected = scope.clone();
            discover(selected, &home, config::variable, cwd, policy).await?
        }
    };
    snapshot.prompt.insert_str(0, &profile.prompt);
    for (source, prompt) in skills::load(&profile.skills, policy, cwd).await? {
        let path = skills::path(&source).to_owned();
        let key = path.display().to_string();
        let fingerprint = digest::text(&prompt);
        snapshot.digests.insert(key, fingerprint);
        snapshot.files.push(path);
        snapshot.skills.push(source);
        snapshot.prompt.push_str("\n\n");
        snapshot.prompt.push_str(&prompt);
    }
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

pub async fn cli_prompt(value: &str, hashes: &mut Files) -> Result<String, Error> {
    if value.is_empty() || value.contains('\n') {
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
    let key = std::env::current_dir()?.join(path).display().to_string();
    let hash = digest::text(&text);
    hashes.insert(key, hash);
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
            if text.trim().is_empty() {
                continue;
            }
            append(snapshot, path, &text);
            break 'search;
        }
    }
    Ok(())
}

fn append(snapshot: &mut Snapshot, path: PathBuf, text: &str) {
    let header = if snapshot.files.is_empty() {
        "\n\nWorkspace instructions, in order. More specific instructions below take precedence:\n"
    } else {
        "\n\n---\n\n"
    };
    snapshot.prompt.push_str(header);
    let body = text.trim();
    snapshot.prompt.push_str(body);
    let source = path.display().to_string();
    let hash = digest::text(text);
    let key = source.clone();
    snapshot.hashes.insert(key, hash);
    let fingerprint = digest::text(body);
    snapshot.digests.insert(source, fingerprint);
    snapshot.files.push(path);
}

fn granted<'grants, T>(
    names: &[String],
    grants: &'grants BTreeMap<String, T>,
) -> Result<Vec<&'grants T>, Error> {
    names
        .iter()
        .map(|name| {
            grants.get(name).ok_or_else(|| {
                let reason = format!("Instruction source not granted: {name:?}");
                Error::Policy(reason)
            })
        })
        .collect()
}

pub async fn discover<F>(
    scope: Scope,
    home: &Path,
    variable: F,
    cwd: &Path,
    policy: &Path,
) -> Result<Snapshot, Error>
where
    F: Fn(&str) -> Option<PathBuf>,
{
    let Reply::Order(order) = evaluate(policy, Request::Order)
        .await
        .map_err(Error::Policy)?
    else {
        let reason = "unexpected reply for order".into();
        let error = Error::Policy(reason);
        return Err(error);
    };
    let grants: Grants = serde_json::from_str(include_str!("instruction_grants.json"))?;
    let global = granted(&order.global, &grants.global)?;
    let project = granted(&order.project, &grants.project)?;
    let mut snapshot = Snapshot::default();
    if scope == Scope::All {
        let roots = global
            .into_iter()
            .map(|source| {
                let root = source.variable.as_deref().and_then(&variable);
                match root {
                    Some(path) => path,
                    None => home.join(&source.directory),
                }
            })
            .collect::<Vec<_>>();
        first(&mut snapshot, &roots).await?;
    }
    let ancestors = ancestors(home, cwd).await?;
    for dir in ancestors.into_iter().rev() {
        let directories = project
            .iter()
            .map(|path| dir.join(path))
            .collect::<Vec<_>>();
        first(&mut snapshot, &directories).await?;
    }
    Ok(snapshot)
}
