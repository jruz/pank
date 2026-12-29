use crate::diff;
use crate::edit::{self, BatchLimit};
use pank_gleam::contracts::chat::EditLine;
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Write as _},
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    patch: String,
}

pub struct Plan(Vec<Change>);

struct Change {
    action: Action,
    path: PathBuf,
}

enum Action {
    Add(String),
    Delete,
    Update {
        destination: Option<PathBuf>,
        hunks: Vec<Hunk>,
    },
}

struct Hunk {
    after: Vec<String>,
    anchor: Option<String>,
    before: Vec<String>,
    eof: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Edit(#[from] edit::Error),
    #[error("hunk {0} did not match; check context and order")]
    Hunk(usize),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("Invalid or repeated workspace path: {0}")]
    Path(PathBuf),
    #[error("Publication failed: {0}; rollback failed: {1:?}")]
    Rollback(io::Error, Vec<String>),
    #[error("Invalid patch: {0}")]
    Syntax(&'static str),
    #[error("{0}: {1}")]
    Target(PathBuf, #[source] Box<Self>),
}

struct Source {
    file: fs::File,
    original: String,
    path: PathBuf,
}

enum Prepared {
    Create(PathBuf, String),
    Move(Source, PathBuf, String),
    Remove(Source),
    Replace(Source, String),
}

enum Step<'file> {
    Install(&'file Path, &'file str, tempfile::NamedTempFile),
    Save(&'file Path, tempfile::TempPath),
}

enum Undo<'file> {
    Remove(Source),
    Restore(&'file Path, tempfile::TempPath),
}

type Lines<'file> = std::iter::Peekable<std::str::Lines<'file>>;

fn path(name: &str) -> Result<PathBuf, Error> {
    let target = PathBuf::from(name);
    if name.contains('\0') || name.split('/').any(|part| matches!(part, "" | "." | "..")) {
        let error = Error::Path(target);
        return Err(error);
    }
    Ok(target)
}

fn hunk(header: &str, lines: &mut Lines<'_>) -> Result<Hunk, Error> {
    let anchor = if header == "@@" {
        None
    } else {
        let missing = Error::Syntax("expected @@ or @@ anchor");
        let text = header
            .strip_prefix("@@ ")
            .filter(|line| !line.is_empty())
            .ok_or(missing)?;
        let value = text.to_owned();
        Some(value)
    };
    let mut before = Vec::new();
    let mut after = Vec::new();
    let mut changed = false;
    while let Some(line) = lines.next_if(|line| !line.starts_with(['@', '*'])) {
        if let Some(text) = line.strip_prefix('+') {
            changed = true;
            let value = text.to_owned();
            after.push(value);
        } else if let Some(text) = line.strip_prefix('-') {
            changed = true;
            let value = text.to_owned();
            before.push(value);
        } else if let Some(text) = line.strip_prefix(' ') {
            let old = text.to_owned();
            let new = text.to_owned();
            before.push(old);
            after.push(new);
        } else {
            let error = Error::Syntax("prefix hunk lines with space, + or -");
            return Err(error);
        }
    }
    if !changed {
        let error = Error::Syntax("hunk needs a change");
        return Err(error);
    }
    let eof = lines.next_if_eq(&"*** End of File").is_some();
    Ok(Hunk {
        after,
        anchor,
        before,
        eof,
    })
}

fn update(lines: &mut Lines<'_>) -> Result<Action, Error> {
    let destination = lines
        .peek()
        .and_then(|line| line.strip_prefix("*** Move to: "))
        .map(path)
        .transpose()?;
    if destination.is_some() {
        lines.next();
    }
    let mut hunks = Vec::new();
    while let Some(header) = lines.next_if(|line| line.starts_with("@@")) {
        let chunk = hunk(header, lines)?;
        let last = chunk.eof;
        hunks.push(chunk);
        if last {
            break;
        }
    }
    if destination.is_none() && hunks.is_empty() {
        let error = Error::Syntax("update needs @@ hunks or a move");
        return Err(error);
    }
    Ok(Action::Update { destination, hunks })
}

fn change(header: &str, lines: &mut Lines<'_>) -> Result<Change, Error> {
    let missing = Error::Syntax("expected file header");
    let (kind, name) = header.split_once(": ").ok_or(missing)?;
    let path = path(name)?;
    let action = match kind {
        "*** Add File" => {
            let mut text = String::new();
            while let Some(line) = lines.next_if(|line| line.starts_with('+')) {
                let prefix = Error::Syntax("expected +line");
                let content = line.strip_prefix('+').ok_or(prefix)?;
                text.push_str(content);
                text.push('\n');
            }
            Action::Add(text)
        }
        "*** Delete File" => Action::Delete,
        "*** Update File" => update(lines)?,
        _ => {
            let error = Error::Syntax("expected Add, Delete or Update File");
            return Err(error);
        }
    };
    Ok(Change { action, path })
}

fn destination(action: &Action) -> Option<&PathBuf> {
    match action {
        Action::Update { destination, .. } => destination.as_ref(),
        Action::Add(_) | Action::Delete => None,
    }
}

pub fn parse(input: &Input, limit: BatchLimit) -> Result<Plan, Error> {
    let mut body = input.patch.lines();
    if body.next() != Some("*** Begin Patch") || body.next_back() != Some("*** End Patch") {
        let error = Error::Syntax("expected *** Begin Patch and *** End Patch");
        return Err(error);
    }
    let mut lines = body.peekable();
    let mut changes = Vec::new();
    let mut paths = BTreeSet::new();
    let mut count = 0;
    while let Some(header) = lines.next() {
        let entry = change(header, &mut lines)?;
        count += match &entry.action {
            Action::Update { hunks, .. } => hunks.len().max(1),
            Action::Add(_) | Action::Delete => 1,
        };
        let moved = destination(&entry.action);
        for target in std::iter::once(&entry.path).chain(moved) {
            let key = target.clone();
            if !paths.insert(key) {
                let duplicate = target.clone();
                let error = Error::Path(duplicate);
                return Err(error);
            }
        }
        changes.push(entry);
    }
    edit::validate_count(limit, count)?;
    let plan = Plan(changes);
    Ok(plan)
}

pub fn permissions(plan: &Plan) -> Vec<(&'static str, String)> {
    let mut calls = Vec::new();
    for change in &plan.0 {
        let moved = destination(&change.action);
        for target in std::iter::once(&change.path).chain(moved) {
            let arguments = serde_json::json!({"path":target}).to_string();
            calls.push(("edit", arguments.clone()));
            if target != &change.path || matches!(change.action, Action::Add(_)) {
                calls.push(("write", arguments));
            }
        }
    }
    calls
}

fn locate(lines: &[&str], chunk: &Hunk) -> Option<usize> {
    let offset = match &chunk.anchor {
        Some(anchor) => lines.iter().position(|line| line == anchor)? + 1,
        None => 0,
    };
    let size = chunk.before.len();
    if size == 0 {
        if chunk.eof || chunk.anchor.is_none() {
            let end = lines.len();
            return Some(end);
        }
        return Some(offset);
    }
    let rest = lines.get(offset..)?;
    if chunk.eof {
        let start = rest.len().checked_sub(size)?;
        return (rest.get(start..)? == chunk.before).then_some(offset + start);
    }
    let start = rest
        .windows(size)
        .position(|window| window == chunk.before)?;
    Some(offset + start)
}

fn render(original: &str, hunks: &[Hunk]) -> Result<String, Error> {
    let crlf = original.matches("\r\n").count();
    if crlf > 0 && crlf != original.matches('\n').count() {
        let error = Error::Syntax("cannot edit mixed LF and CRLF endings");
        return Err(error);
    }
    let mut remaining = original.lines().collect::<Vec<_>>();
    let mut result = Vec::new();
    for (index, chunk) in hunks.iter().enumerate() {
        let missing = Error::Hunk(index + 1);
        let start = locate(&remaining, chunk).ok_or(missing)?;
        let tail = remaining.split_off(start);
        result.append(&mut remaining);
        let inserted = chunk.after.iter().map(String::as_str);
        result.extend(inserted);
        let size = chunk.before.len();
        remaining = tail.into_iter().skip(size).collect();
    }
    result.append(&mut remaining);
    let newline = if original.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut text = result.join(newline);
    if !result.is_empty() && (original.is_empty() || original.ends_with('\n')) {
        text.push_str(newline);
    }
    Ok(text)
}

fn resolve(root: &Path, relative: &Path) -> Result<PathBuf, Error> {
    let target = root.join(relative);
    let missing = Error::Syntax("missing parent");
    let parent = target.parent().ok_or(missing)?;
    if fs::canonicalize(parent)? != parent || !fs::metadata(parent)?.is_dir() {
        let error = Error::Path(target);
        return Err(error);
    }
    Ok(target)
}

fn vacant(target: &Path) -> Result<(), Error> {
    if let Err(error) = fs::symlink_metadata(target) {
        if error.kind() != io::ErrorKind::NotFound {
            let failure = Error::Io(error);
            return Err(failure);
        }
        Ok(())
    } else {
        let file = target.to_owned();
        let error = Error::Path(file);
        Err(error)
    }
}

fn prepare(root: &Path, change: &Change) -> Result<Prepared, Error> {
    let target = resolve(root, &change.path)?;
    if let Action::Add(text) = &change.action {
        vacant(&target)?;
        let content = text.clone();
        let prepared = Prepared::Create(target, content);
        return Ok(prepared);
    }
    let (file, original) = edit::read(&target)?;
    let source = Source {
        path: target,
        file,
        original,
    };
    let Action::Update { destination, hunks } = &change.action else {
        let prepared = Prepared::Remove(source);
        return Ok(prepared);
    };
    let text = if hunks.is_empty() {
        source.original.clone()
    } else {
        render(&source.original, hunks)?
    };
    if let Some(relative) = destination {
        let output = resolve(root, relative)?;
        vacant(&output)?;
        let prepared = Prepared::Move(source, output, text);
        return Ok(prepared);
    }
    let prepared = Prepared::Replace(source, text);
    Ok(prepared)
}

fn verify(source: &Source) -> Result<(), Error> {
    let (current, text) = edit::read(&source.path)?;
    let initial = source.file.metadata()?;
    let metadata = current.metadata()?;
    if text != source.original || initial.ino() != metadata.ino() || initial.dev() != metadata.dev()
    {
        let error = Error::Edit(edit::Error::Changed);
        return Err(error);
    }
    Ok(())
}

fn temporary(target: &Path) -> io::Result<tempfile::NamedTempFile> {
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::other("missing parent"))?;
    tempfile::NamedTempFile::new_in(parent)
}

fn stage(change: &Prepared) -> Result<Vec<Step<'_>>, Error> {
    let source = match change {
        Prepared::Create(..) => None,
        Prepared::Remove(input) | Prepared::Replace(input, _) | Prepared::Move(input, _, _) => {
            Some(input)
        }
    };
    let mut steps = Vec::new();
    if let Some(input) = source {
        let backup = temporary(&input.path)?.into_temp_path();
        let save = Step::Save(&input.path, backup);
        steps.push(save);
    }
    let (target, text) = match change {
        Prepared::Create(path, text) | Prepared::Move(_, path, text) => (path, text),
        Prepared::Replace(input, text) => (&input.path, text),
        Prepared::Remove(_) => return Ok(steps),
    };
    let mut output = temporary(target)?;
    let bytes = text.as_bytes();
    output.write_all(bytes)?;
    if let Some(input) = source {
        let permissions = input.file.metadata()?.permissions();
        output.as_file().set_permissions(permissions)?;
    }
    output.as_file().sync_all()?;
    let install = Step::Install(target, text, output);
    steps.push(install);
    Ok(steps)
}

fn recheck(change: &Prepared) -> Result<(), Error> {
    match change {
        Prepared::Create(target, _) => vacant(target),
        Prepared::Remove(source) | Prepared::Replace(source, _) => verify(source),
        Prepared::Move(source, target, _) => {
            verify(source)?;
            vacant(target)
        }
    }
}

fn publish(step: Step<'_>) -> io::Result<Undo<'_>> {
    let undo = match step {
        Step::Save(path, backup) => {
            fs::rename(path, &backup)?;
            Undo::Restore(path, backup)
        }
        Step::Install(path, text, output) => {
            let file = output
                .persist_noclobber(path)
                .map_err(|error| error.error)?;
            let installed = Source {
                file,
                original: text.to_owned(),
                path: path.to_owned(),
            };
            Undo::Remove(installed)
        }
    };
    Ok(undo)
}

fn remove_installed(installed: &Source) -> Result<(), Error> {
    verify(installed)?;
    fs::remove_file(&installed.path)?;
    Ok(())
}

fn rollback(actions: Vec<Undo<'_>>, cause: io::Error) -> Error {
    let mut failures = Vec::new();
    for action in actions.into_iter().rev() {
        match action {
            Undo::Restore(path, backup) => {
                if let Err(mut failure) = backup.persist_noclobber(path) {
                    failure.path.disable_cleanup(true);
                    let message = format!(
                        "restore {} from {}: {}",
                        path.display(),
                        failure.path.display(),
                        failure.error
                    );
                    failures.push(message);
                }
            }
            Undo::Remove(installed) => {
                if let Err(error) = remove_installed(&installed) {
                    let message = format!("remove {}: {error}", installed.path.display());
                    failures.push(message);
                }
            }
        }
    }
    if failures.is_empty() {
        return Error::Io(cause);
    }
    Error::Rollback(cause, failures)
}

fn preview(plan: &Plan, changes: &[Prepared]) -> Vec<EditLine> {
    let mut lines = Vec::new();
    for (change, prepared) in plan.0.iter().zip(changes) {
        if diff::full(&mut lines) {
            break;
        }
        let path = diff::path(&change.path);
        let (header, before, after) = match prepared {
            Prepared::Create(_, text) => (EditLine::Created(path), "", text.as_str()),
            Prepared::Remove(source) => (EditLine::Deleted(path), source.original.as_str(), ""),
            Prepared::Move(source, _, text) | Prepared::Replace(source, text) => {
                let header = match destination(&change.action) {
                    Some(to) => {
                        let target = diff::path(to);
                        EditLine::Moved(path, target)
                    }
                    None if source.original == *text => continue,
                    None => EditLine::Updated(path),
                };
                (header, source.original.as_str(), text.as_str())
            }
        };
        lines.push(header);
        diff::changes(&mut lines, before, after);
    }
    lines
}

pub fn apply(plan: &Plan, cwd: Option<&Path>) -> Result<edit::Applied, Error> {
    let root = match cwd {
        Some(base) => fs::canonicalize(base)?,
        None => std::env::current_dir()?,
    };
    let mut changes = Vec::new();
    for change in &plan.0 {
        let prepared = prepare(&root, change).map_err(|error| {
            let file = change.path.clone();
            let cause = Box::new(error);
            Error::Target(file, cause)
        })?;
        changes.push(prepared);
    }
    let mut steps = Vec::new();
    for change in &changes {
        let staged = stage(change)?;
        steps.extend(staged);
    }
    for change in &changes {
        recheck(change)?;
    }
    let mut actions = Vec::new();
    for step in steps {
        match publish(step) {
            Ok(undo) => actions.push(undo),
            Err(cause) => {
                let error = rollback(actions, cause);
                return Err(error);
            }
        }
    }
    let lines = preview(plan, &changes);
    Ok(edit::Applied {
        summary: format!("Applied patch to {} files", changes.len()),
        lines,
    })
}
