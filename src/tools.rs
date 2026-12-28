use crate::{
    bounded, command_output, hooks, javascript, jobs,
    lifecycle::{self, Tool},
    modules::Extension,
    operation::{self, Operation, Outcome},
    shell,
};
use std::io::{Read as _, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::{fs, io, sync::Arc};
use tokio::sync::mpsc;

const WRITE_LIMIT: usize = 0x0010_0000;

pub type Step = (usize, Operation);
pub type Progress = mpsc::UnboundedSender<Step>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Arguments(#[from] serde_json::Error),
    #[error("Code Mode: {0}")]
    Code(&'static str),
    #[error("{0}")]
    Denied(String),
    #[error(transparent)]
    Edit(#[from] crate::edit::Error),
    #[error("{0}")]
    Evaluation(String),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Job(#[from] jobs::Error),
    #[error(transparent)]
    Log(#[from] command_output::Error),
    #[error("Expected a regular file")]
    NotFile,
    #[error(transparent)]
    Output(#[from] bounded::Error),
    #[error("Tool progress stopped: {0}")]
    Progress(#[from] mpsc::error::SendError<Step>),
    #[error("Invalid tools.scm registry")]
    Registry,
    #[error(transparent)]
    Shell(#[from] shell::Error),
    #[error(transparent)]
    Task(#[from] tokio::task::JoinError),
    #[error("Unknown tool: {0}")]
    Unknown(String),
    #[error("Write exceeds 1048576 bytes")]
    WriteLimit,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Code {
    #[serde(default)]
    language: Language,
    paths: Vec<Source>,
    source: String,
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Language {
    JavaScript,
    #[default]
    Scheme,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Source {
    Path(PathBuf),
    Query(Read),
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    path: PathBuf,
    #[serde(flatten)]
    query: crate::log_read::Query,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Write {
    content: String,
    path: PathBuf,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Capability {
    Codemode,
    Compact,
    Edit,
    #[serde(skip)]
    Extension,
    Jobs,
    Preview,
    Read,
    Scheme,
    Sessions(Query),
    Shell,
    #[serde(alias = "selection")]
    Unavailable,
    Usage,
    Write,
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Query {
    List,
    Read,
    Search,
}

pub struct Access<'policy> {
    pub enabled: Vec<javascript::Tool>,
    pub handlers: Option<&'policy Path>,
}

pub struct Registry {
    pub actions: std::collections::BTreeMap<String, Capability>,
    pub definitions: serde_json::Value,
    pub missing: Vec<String>,
    pub unavailable: std::collections::BTreeSet<String>,
}

pub async fn registry(path: Option<&std::path::Path>) -> Result<Registry, Error> {
    let source = hooks::policy(path, Extension::Tools, "tool-registry", &[]).await;
    let Ok(Some(json)) = source else {
        return Err(Error::Registry);
    };
    let entries: Vec<(Capability, serde_json::Value)> = serde_json::from_str(&json)?;
    let mut actions = std::collections::BTreeMap::new();
    let mut definitions = Vec::new();
    let mut unavailable = std::collections::BTreeSet::new();
    for (action, schema) in entries {
        let name = schema
            .get("name")
            .and_then(serde_json::Value::as_str)
            .filter(|field| !field.is_empty())
            .ok_or(Error::Registry)?;
        if actions.contains_key(name) || unavailable.contains(name) {
            return Err(Error::Registry);
        }
        let name = name.to_owned();
        if matches!(action, Capability::Unavailable) {
            unavailable.insert(name);
            continue;
        }
        actions.insert(name, action);
        definitions.push(schema);
    }
    let definitions = serde_json::Value::Array(definitions);
    Ok(Registry {
        actions,
        definitions,
        missing: Vec::new(),
        unavailable,
    })
}

fn resolve(cwd: Option<&Path>, path: PathBuf) -> PathBuf {
    match cwd {
        Some(base) if path.is_relative() => base.join(path),
        Some(_) | None => path,
    }
}

fn open_file(value: &Path, write: bool) -> Result<fs::File, Error> {
    let file = fs::OpenOptions::new()
        .read(!write)
        .write(write)
        .create(write)
        .mode(0o600)
        .custom_flags(nix::libc::O_NONBLOCK)
        .open(value)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(Error::NotFile);
    }
    Ok(file)
}

fn read_file(value: &Path) -> Result<String, Error> {
    let file = open_file(value, false)?;
    let mut bytes = Vec::new();
    file.take(bounded::LIMIT + 1).read_to_end(&mut bytes)?;
    let text = bounded::text(&bytes)?;
    Ok(text)
}

fn write_file(arguments: &Write) -> Result<String, Error> {
    if arguments.content.len() > WRITE_LIMIT {
        return Err(Error::WriteLimit);
    }
    let mut file = open_file(&arguments.path, true)?;
    file.set_len(0)?;
    let bytes = arguments.content.as_bytes();
    file.write_all(bytes)?;
    Ok(format!("Wrote {} bytes", arguments.content.len()))
}

fn code_paths(arguments: &str) -> Result<Vec<PathBuf>, Error> {
    let code: Code = serde_json::from_str(arguments)?;
    if code.paths.len() > 8 {
        let error = Error::Code("expected up to eight paths");
        return Err(error);
    }
    let paths = code
        .paths
        .into_iter()
        .map(|source| match source {
            Source::Path(path) => path,
            Source::Query(query) => query.path,
        })
        .collect();
    Ok(paths)
}

async fn check<'call>(
    registry: Option<&jobs::Registry>,
    handlers: Option<&Path>,
    tool: Tool<'call>,
    paths: &[PathBuf],
) -> Result<lifecycle::Checked<'call>, Error> {
    let reserve = match registry.map(jobs::reserve) {
        Some(shared) => Arc::clone(shared),
        None => Arc::default(),
    };
    let result = lifecycle::check(&reserve, handlers, tool, paths).await;
    result.map_err(Error::Denied)
}

pub fn reads(action: Option<&Capability>, arguments: &str) -> Result<Vec<PathBuf>, Error> {
    if matches!(action, Some(Capability::Codemode)) {
        return code_paths(arguments);
    }
    let paths = Vec::new();
    Ok(paths)
}

pub fn execute<'call>(
    name: &'call str,
    arguments: &'call str,
) -> futures_util::future::BoxFuture<'call, Result<String, Error>> {
    let task = execute_in(name, arguments, None);
    Box::pin(task)
}

#[tracing::instrument(skip_all)]
pub async fn execute_in(name: &str, arguments: &str, cwd: Option<&Path>) -> Result<String, Error> {
    let call = Tool {
        arguments,
        cwd,
        name,
    };
    let paths = match name {
        "codemode" => code_paths(arguments)?,
        _ => Vec::new(),
    };
    let checked = check(None, None, call, &paths).await?;
    execute_checked(checked).await
}

pub async fn execute_checked(checked: lifecycle::Checked<'_>) -> Result<String, Error> {
    let arguments = lifecycle::arguments(&checked);
    let cwd = lifecycle::directory(&checked);
    let name = lifecycle::tool(&checked);
    match name {
        "edit" => {
            let edit = serde_json::from_str(arguments)?;
            let workspace = cwd.map(Path::to_owned);
            let result = tokio::task::spawn_blocking(move || {
                let directory = workspace.as_deref();
                crate::edit::apply_in(&edit, directory)
            })
            .await??;
            Ok(result)
        }
        "codemode" => {
            let (progress, steps) = mpsc::unbounded_channel();
            let access = read_only();
            let result = code_checked(checked, &progress, None, "", None, access).await;
            drop(steps);
            result
        }
        "read" => read_checked(checked, None, "", None).await,
        "shell" => {
            let (output, _) = shell::run(None, arguments, cwd).await?;
            Ok(output)
        }
        "write" => {
            let mut arguments: Write = serde_json::from_str(arguments)?;
            arguments.path = resolve(cwd, arguments.path);
            tokio::task::spawn_blocking(move || write_file(&arguments)).await?
        }
        _ => {
            let value = name.to_owned();
            let failure = Error::Unknown(value);
            Err(failure)
        }
    }
}

async fn track<T, E>(
    progress: &Progress,
    index: usize,
    task: impl Future<Output = Result<T, E>>,
) -> Result<Result<T, E>, Error> {
    let started = operation::start();
    progress.send((index, started))?;
    let result = task.await;
    let outcome = result.as_ref().map_or(Outcome::Error, |_| Outcome::Success);
    let settled = operation::settle(started, outcome);
    progress.send((index, settled))?;
    Ok(result)
}

async fn load(path: &Path) -> Result<String, Error> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || read_file(&path)).await?
}

pub async fn read_observed(
    arguments: &str,
    cwd: Option<&Path>,
    observer: Option<&crate::experiment::Recorder>,
    call: &str,
    registry: Option<&jobs::Registry>,
) -> Result<String, Error> {
    let tool = Tool {
        arguments,
        cwd,
        name: "read",
    };
    let checked = check(registry, None, tool, &[]).await?;
    read_checked(checked, observer, call, registry).await
}

pub async fn read_checked(
    checked: lifecycle::Checked<'_>,
    observer: Option<&crate::experiment::Recorder>,
    call: &str,
    registry: Option<&jobs::Registry>,
) -> Result<String, Error> {
    let raw = lifecycle::arguments(&checked);
    let cwd = lifecycle::directory(&checked);
    let arguments: Read = serde_json::from_str(raw)?;
    source(arguments, cwd, observer, call, registry).await
}

async fn source(
    arguments: Read,
    cwd: Option<&Path>,
    observer: Option<&crate::experiment::Recorder>,
    call: &str,
    registry: Option<&jobs::Registry>,
) -> Result<String, Error> {
    if let Some(path) = arguments.path.to_str()
        && path.starts_with("job://")
    {
        let owner = registry.ok_or(command_output::Error::Missing)?;
        let logs = jobs::logs(owner, path).await?;
        let output = crate::log_read::read(logs, arguments.query).await?;
        return Ok(output);
    }
    let path = resolve(cwd, arguments.path);
    let text = load(&path).await?;
    crate::experiment::read(observer, call, &path, &text).await;
    Ok(text)
}

pub async fn codemode(
    arguments: &str,
    progress: &Progress,
    cwd: Option<&Path>,
) -> Result<String, Error> {
    code_observed(arguments, progress, cwd, None, "", None).await
}

pub async fn code_observed(
    arguments: &str,
    progress: &Progress,
    cwd: Option<&Path>,
    observer: Option<&crate::experiment::Recorder>,
    call: &str,
    registry: Option<&jobs::Registry>,
) -> Result<String, Error> {
    let tool = Tool {
        arguments,
        cwd,
        name: "codemode",
    };
    let paths = code_paths(arguments)?;
    let checked = check(registry, None, tool, &paths).await?;
    let access = read_only();
    code_checked(checked, progress, observer, call, registry, access).await
}

fn read_only() -> Access<'static> {
    Access {
        enabled: vec![javascript::Tool::Read],
        handlers: None,
    }
}

async fn nested(
    method: javascript::Tool,
    arguments: String,
    handlers: Option<&Path>,
    cwd: Option<&Path>,
    observer: Option<&crate::experiment::Recorder>,
    call: &str,
    registry: Option<&jobs::Registry>,
) -> Result<javascript::Output, Error> {
    let name = match &method {
        javascript::Tool::Extension(name) => name.as_str(),
        javascript::Tool::Read => "read",
        javascript::Tool::Shell => "shell",
    };
    let tool = Tool {
        arguments: &arguments,
        cwd,
        name,
    };
    let checked = check(registry, handlers, tool, &[]).await?;
    match method {
        javascript::Tool::Extension(extension) => {
            let jobs = registry.ok_or(Error::Registry)?;
            let emitter = jobs::emitter(jobs);
            let text = crate::events::invoke(emitter, extension, arguments)
                .await
                .map_err(Error::Evaluation)?;
            let response = javascript::Output::Text(text);
            Ok(response)
        }
        javascript::Tool::Read => {
            let text = read_checked(checked, observer, call, registry).await?;
            let response = javascript::Output::Text(text);
            Ok(response)
        }
        javascript::Tool::Shell => {
            let jobs = registry.ok_or(Error::Registry)?;
            let file = handlers.map(|path| path.with_file_name("agent.scm"));
            let policy = file.as_deref();
            let result = jobs::shell_result(jobs, policy, checked).await?;
            let response = javascript::Output::Shell(result);
            Ok(response)
        }
    }
}

pub async fn code_checked(
    checked: lifecycle::Checked<'_>,
    progress: &Progress,
    observer: Option<&crate::experiment::Recorder>,
    call: &str,
    registry: Option<&jobs::Registry>,
    access: Access<'_>,
) -> Result<String, Error> {
    let raw = lifecycle::arguments(&checked);
    let cwd = lifecycle::directory(&checked);
    let code: Code = serde_json::from_str(raw)?;
    if code.paths.len() > 8 || code.source.len() > 0x0001_0000 {
        let error = Error::Code("expected up to eight paths and 65536 source bytes");
        return Err(error);
    }
    let decisions = lifecycle::inputs(checked);
    if decisions.len() != code.paths.len() {
        let error = Error::Code("missing input checks");
        return Err(error);
    }
    let denied = !decisions.is_empty() && decisions.iter().all(Result::is_err);
    let requests = code.paths.into_iter().map(|source| match source {
        Source::Path(path) => Read {
            path,
            query: crate::log_read::Query::default(),
        },
        Source::Query(query) => query,
    });
    let (paths, requests): (Vec<_>, Vec<_>) = requests
        .map(|request| (request.path.display().to_string(), request))
        .unzip();
    let reads =
        requests
            .into_iter()
            .zip(decisions)
            .enumerate()
            .map(|(index, (request, decision))| {
                let task = async move {
                    decision.map_err(Error::Denied)?;
                    source(request, cwd, observer, call, registry).await
                };
                track(progress, index, task)
            });
    let results = futures_util::future::join_all(reads).await;
    let mut files = Vec::new();
    let mut report = String::new();
    for (index, result) in results.into_iter().enumerate() {
        match result? {
            Ok(text) => {
                let input = Some(text);
                files.push(input);
            }
            Err(error) => {
                let number = index + 1;
                let notice = format!("File {number}: {error}\n");
                report.push_str(&notice);
                files.push(None);
            }
        }
    }
    if denied {
        let error = Error::Denied(report);
        return Err(error);
    }
    let script = files.len();
    let evaluation = async move {
        match code.language {
            Language::Scheme => hooks::code(code.source, files).await.map_err(Error::Code),
            Language::JavaScript => {
                let invoke = |method, arguments| async move {
                    nested(
                        method,
                        arguments,
                        access.handlers,
                        cwd,
                        observer,
                        call,
                        registry,
                    )
                    .await
                    .map_err(|error| error.to_string())
                };
                javascript::run(code.source, files, paths, access.enabled, invoke)
                    .await
                    .map_err(|error| Error::Evaluation(format!("Code Mode: JavaScript: {error}")))
            }
        }
    };
    let text = track(progress, script, evaluation)
        .await?
        .map_err(|error| {
            if report.is_empty() {
                return error;
            }
            let message = format!("{report}{error}");
            Error::Evaluation(message)
        })?;
    report.push_str(&text);
    let bytes = report.as_bytes();
    let output = bounded::text(bytes)?;
    Ok(output)
}
