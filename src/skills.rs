use crate::instruction_files::{LIMIT, ancestors, read};
use crate::{config, hooks, modules::Extension};
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};
use tokio::fs;

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Discovery {
    All,
    Disabled,
    Project,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Selection {
    pub discovery: Discovery,
    pub excluded: Vec<String>,
    pub inject: bool,
    pub paths: Vec<String>,
}

#[derive(Debug, Eq, PartialEq, serde::Serialize)]
pub struct Source {
    description: String,
    directory: PathBuf,
    name: String,
    path: PathBuf,
    scope: &'static str,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Ambiguous explicit skill '{0}': {1} and {2}")]
    Ambiguous(String, PathBuf, PathBuf),
    #[error(transparent)]
    Config(#[from] std::env::VarError),
    #[error("{0}: {1}")]
    File(PathBuf, io::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("Skill exceeds 65536 bytes: {0}")]
    Limit(PathBuf),
    #[error("instructions.scm: {0}")]
    Policy(&'static str),
    #[error("Invalid SKILL.md (expected name and description in frontmatter): {0}")]
    Skill(PathBuf),
}

#[derive(serde::Serialize)]
struct Candidate {
    #[serde(flatten)]
    source: Source,
    text: Option<String>,
}

#[must_use]
pub fn path(source: &Source) -> &Path {
    &source.path
}

fn block(lines: std::str::Lines<'_>, folded: bool) -> String {
    let mut text = String::new();
    for line in lines.take_while(|line| line.is_empty() || line.starts_with(' ')) {
        let content = line.trim();
        if !text.is_empty() {
            if !folded || content.is_empty() {
                text.push('\n');
            }
            if folded && !content.is_empty() && !text.ends_with('\n') {
                text.push(' ');
            }
        }
        text.push_str(content);
    }
    text
}

fn field(header: &str, key: &str) -> Option<String> {
    let mut lines = header.lines();
    let raw = lines.find_map(|line| line.strip_prefix(key))?.trim();
    if lines.clone().any(|line| line.starts_with(key)) {
        return None;
    }
    let value = match raw {
        ">" | ">-" | ">+" => block(lines, true),
        "|" | "|-" | "|+" => block(lines, false),
        _ => raw.trim_matches(['\'', '"']).to_owned(),
    };
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let field = value.to_owned();
    Some(field)
}

fn metadata(text: &str) -> Option<(String, String)> {
    let normalized = text.replace("\r\n", "\n");
    let front = normalized.strip_prefix("---\n")?;
    let (header, end) = front.split_once("\n---")?;
    if !end.is_empty() && !end.starts_with('\n') {
        return None;
    }
    let name = field(header, "name:")?;
    let description = field(header, "description:")?;
    Some((name, description))
}

fn failure(path: &Path, error: io::Error) -> Error {
    let file = path.to_owned();
    Error::File(file, error)
}

async fn candidate(path: PathBuf, scope: &'static str, inject: bool) -> Result<Candidate, Error> {
    let text = read(&path).await.map_err(|error| failure(&path, error))?;
    if text.len() > LIMIT {
        let error = Error::Limit(path);
        return Err(error);
    }
    let Some((name, description)) = metadata(&text) else {
        let error = Error::Skill(path);
        return Err(error);
    };
    let Some(parent) = path.parent() else {
        let error = Error::Skill(path);
        return Err(error);
    };
    let directory = parent.to_owned();
    let source = Source {
        description,
        directory,
        name,
        path,
        scope,
    };
    let item = Candidate {
        source,
        text: inject.then_some(text),
    };
    Ok(item)
}

async fn entries(root: &Path) -> Result<Vec<PathBuf>, Error> {
    let mut paths = Vec::new();
    if !fs::try_exists(root)
        .await
        .map_err(|error| failure(root, error))?
    {
        return Ok(paths);
    }
    let mut directory = fs::read_dir(root)
        .await
        .map_err(|error| failure(root, error))?;
    while let Some(entry) = directory.next_entry().await? {
        let folder = entry.path();
        if !fs::metadata(&folder)
            .await
            .map_err(|error| failure(&folder, error))?
            .is_dir()
        {
            continue;
        }
        let path = folder.join("SKILL.md");
        if fs::try_exists(&path)
            .await
            .map_err(|error| failure(&path, error))?
        {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

async fn roots(scope: &Discovery, cwd: &Path) -> Result<Vec<(&'static str, PathBuf)>, Error> {
    let mut roots = Vec::new();
    if *scope == Discovery::Disabled {
        return Ok(roots);
    }
    let (home, _) = config::instruction_roots()?;
    if *scope == Discovery::All {
        let base = config::directory()?;
        let global = cwd.join(base).join("skills");
        roots.push(("global", global));
        let personal = home.join(".pank/skills");
        roots.push(("home", personal));
    }
    for ancestor in ancestors(&home, cwd).await?.into_iter().rev() {
        let directory = ancestor.join(".pank/skills");
        roots.push(("project", directory));
    }
    Ok(roots)
}

async fn explicit(cwd: &Path, value: &str) -> Result<PathBuf, Error> {
    let path = cwd.join(value);
    let info = fs::metadata(&path)
        .await
        .map_err(|error| failure(&path, error))?;
    if info.is_dir() {
        let file = path.join("SKILL.md");
        return Ok(file);
    }
    if path.file_name().is_none_or(|name| name != "SKILL.md") {
        let error = Error::Skill(path);
        return Err(error);
    }
    Ok(path)
}

async fn candidates(selection: &Selection, cwd: &Path) -> Result<Vec<Candidate>, Error> {
    let mut items = Vec::new();
    for (scope, root) in roots(&selection.discovery, cwd).await? {
        for path in entries(&root).await? {
            let item = candidate(path, scope, selection.inject).await?;
            items.push(item);
        }
    }
    let mut names = BTreeMap::new();
    for value in &selection.paths {
        let path = explicit(cwd, value).await?;
        let item = candidate(path, "explicit", selection.inject).await?;
        let name = item.source.name.clone();
        let file = item.source.path.clone();
        if let Some(other) = names.insert(name, file)
            && other != item.source.path
        {
            let error = Error::Ambiguous(item.source.name, other, item.source.path);
            return Err(error);
        }
        items.push(item);
    }
    Ok(items)
}

pub async fn load(
    selection: &Selection,
    policy: &Path,
    cwd: &Path,
) -> Result<Vec<(Source, String)>, Error> {
    if selection
        .excluded
        .iter()
        .chain(&selection.paths)
        .any(|value| value.trim().is_empty())
    {
        let error = Error::Policy("expected nonempty skill names and paths");
        return Err(error);
    }
    let items = candidates(selection, cwd).await?;
    if items.is_empty() {
        let empty = Vec::new();
        return Ok(empty);
    }
    let rows = serde_json::to_string(&items).map_err(io::Error::other)?;
    let excluded = serde_json::to_string(&selection.excluded).map_err(io::Error::other)?;
    let file = Some(policy);
    let invalid = || Error::Policy("expected selected skill paths and instructions");
    let result = hooks::policy(
        file,
        Extension::Instructions,
        "skill-instructions",
        &[&rows, &excluded],
    )
    .await
    .map_err(Error::Policy)?
    .ok_or_else(invalid)?;
    let selected: Vec<(PathBuf, String)> =
        serde_json::from_str(&result).map_err(io::Error::other)?;
    let mut available: BTreeMap<_, _> = items
        .into_iter()
        .map(|item| (item.source.path.clone(), item.source))
        .collect();
    selected
        .into_iter()
        .map(|(path, prompt)| {
            let source = available.remove(&path).ok_or_else(invalid)?;
            Ok((source, prompt))
        })
        .collect()
}
