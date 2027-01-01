use crate::{
    bounded, code_budget, command_output,
    edit::{self, Strategy},
    images::{self, Input, Report},
    javascript, jobs,
    lifecycle::{self, Tool},
    modules::Extension,
    operation::{self, Operation, Outcome},
    patch, shell, tool_policy,
};
use futures_util::StreamExt as _;
use pank_gleam::contracts::tools as contract;
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::{fs, io, sync::Arc};
use tokio::sync::mpsc;

pub const REFRESH_MIN_TOKENS: u32 = 50_000;

pub type Step = (usize, Operation);
pub type Progress = mpsc::UnboundedSender<Step>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Arguments(#[from] serde_json::Error),
    #[error(transparent)]
    Ast(#[from] crate::ast_edit::Error),
    #[error("Code Mode: {0}")]
    Code(&'static str),
    #[error("{0}")]
    Denied(String),
    #[error(transparent)]
    Edit(#[from] crate::edit::Error),
    #[error("{0}")]
    Evaluation(String),
    #[error(transparent)]
    Image(#[from] images::Error),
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
    #[error(transparent)]
    Patch(#[from] patch::Error),
    #[error("Tool progress stopped: {0}")]
    Progress(#[from] mpsc::error::SendError<Step>),
    #[error("Invalid tools.gleam registry")]
    Registry,
    #[error(transparent)]
    Shell(#[from] shell::Error),
    #[error(transparent)]
    Task(#[from] tokio::task::JoinError),
    #[error("Unknown tool: {0}")]
    Unknown(String),
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Request {
    Control(javascript::Control),
    Run(Code),
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Code {
    #[serde(default, rename = "language")]
    _language: Language,
    max_output_bytes: Option<usize>,
    paths: Vec<Source>,
    source: String,
    timeout_ms: Option<u64>,
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Language {
    #[default]
    JavaScript,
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

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Capability {
    Codemode,
    Compact,
    #[serde(rename = "debug_errors")]
    DebugErrors,
    #[serde(rename = "debug_ui")]
    DebugUi,
    Edit(edit::Operation),
    #[serde(skip)]
    Extension(crate::events::Registration),
    Jobs,
    #[serde(skip)]
    Listener,
    Read,
    Search(crate::search::Kind),
    Sessions(Query),
    Shell,
    #[serde(rename = "ui_control")]
    UiControl,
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

#[derive(Clone)]
pub struct Registry {
    pub actions: std::collections::BTreeMap<String, Capability>,
    pub definitions: serde_json::Value,
}

pub async fn registry(path: Option<&Path>) -> Result<Registry, Error> {
    let (registry, _diagnostic) = catalog(path, Strategy::All, REFRESH_MIN_TOKENS).await?;
    Ok(registry)
}
pub async fn catalog(
    file: Option<&Path>,
    strategy: Strategy,
    minimum: u32,
) -> io::Result<(Registry, Option<String>)> {
    use std::collections::BTreeMap;
    use tokio::sync::Mutex;
    type Slots = BTreeMap<(PathBuf, Strategy, u32), tool_policy::Revision<Registry>>;
    const EMPTY: Slots = BTreeMap::new();
    static SLOTS: Mutex<Slots> = Mutex::const_new(EMPTY);
    let path = tool_policy::location(Extension::Tools, file);
    let key = (path.clone(), strategy, minimum);
    let mut slots = SLOTS.lock().await;
    let slot = slots.entry(key).or_insert_with(tool_policy::empty);
    let settings = (strategy, minimum);
    let result = tool_policy::refresh(slot, Extension::Tools, &path, prepare, settings).await;
    drop(slots);
    result
}

async fn prepare(source: &str, (strategy, minimum): (Strategy, u32)) -> io::Result<Registry> {
    let choice = match strategy {
        Strategy::Patch => contract::Strategy::Patch,
        Strategy::All => contract::Strategy::All,
        Strategy::Exact => contract::Strategy::Exact,
        Strategy::Hashline => contract::Strategy::Hashline,
    };
    let mut policy = tool_policy::load(source).await?;
    let event = contract::Event::Registry(choice, minimum);
    let json = pank_gleam::contracts::request(&mut policy, event)
        .await
        .map_err(io::Error::other)?;
    decode(json).map_err(io::Error::other)
}
fn decode(json: serde_json::Value) -> Result<Registry, Error> {
    let entries: Vec<(Capability, serde_json::Value)> = serde_json::from_value(json)?;
    let mut actions = std::collections::BTreeMap::new();
    let mut definitions = Vec::new();
    for (action, schema) in entries {
        let name = schema
            .get("name")
            .and_then(serde_json::Value::as_str)
            .filter(|field| !field.is_empty())
            .ok_or(Error::Registry)?;
        if schema.get("type").and_then(serde_json::Value::as_str) != Some("function")
            || schema
                .pointer("/parameters/type")
                .and_then(serde_json::Value::as_str)
                != Some("object")
            || actions.contains_key(name)
        {
            return Err(Error::Registry);
        }
        let name = name.to_owned();
        actions.insert(name, action);
        definitions.push(schema);
    }
    let definitions = serde_json::Value::Array(definitions);
    Ok(Registry {
        actions,
        definitions,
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

fn write_file(arguments: &Write) -> Result<String, Error> {
    let mut file = open_file(&arguments.path, true)?;
    file.set_len(0)?;
    let bytes = arguments.content.as_bytes();
    file.write_all(bytes)?;
    Ok(format!("Wrote {} bytes", arguments.content.len()))
}

fn code_paths(arguments: &str) -> Result<Vec<PathBuf>, Error> {
    let request: Request = serde_json::from_str(arguments)?;
    let Request::Run(code) = request else {
        let paths = Vec::new();
        return Ok(paths);
    };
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
        identity: lifecycle::UNATTACHED,
        arguments,
        cwd,
        name: match name {
            "edit_hashline" | "edit_patch" | "edit_ast" => "edit",
            _ => name,
        },
    };
    let paths = match name {
        "codemode" => code_paths(arguments)?,
        _ => Vec::new(),
    };
    let checked = check(None, None, call, &paths).await?;
    match lifecycle::tool(&checked) {
        "edit" => {
            let bundled = registry(None).await?;
            let Some(Capability::Edit(operation)) = bundled.actions.get(name) else {
                return Err(Error::Registry);
            };
            let owner = jobs::Registry::default();
            edit_checked(checked, *operation, &owner, None)
                .await
                .map(|edit| edit.summary)
        }
        "codemode" => {
            let (progress, steps) = mpsc::unbounded_channel();
            let result = read_only(checked, &progress, None, "", None).await;
            drop(steps);
            result
        }
        "read" => read_checked(checked, None, "", None, Strategy::All)
            .await
            .map(images::display),
        "bash" => {
            let (output, _) = shell::run(None, arguments, cwd).await?;
            Ok(output)
        }
        "write" => write_checked(checked).await,
        _ => {
            let value = name.to_owned();
            let failure = Error::Unknown(value);
            Err(failure)
        }
    }
}

async fn structural_edit(
    checked: lifecycle::Checked<'_>,
    registry: &jobs::Registry,
    handlers: Option<&Path>,
    limit: edit::BatchLimit,
) -> Result<edit::Applied, Error> {
    let arguments = lifecycle::arguments(&checked);
    let request: crate::ast_edit::Request = serde_json::from_str(arguments)?;
    let cwd = lifecycle::directory(&checked);
    let (crate::ast_edit::Request::Preview { path, .. }
    | crate::ast_edit::Request::Apply { path, .. }) = &request;
    let target = match cwd {
        Some(base) => base.join(path),
        None => path.clone(),
    };
    let canonical = tokio::fs::canonicalize(target).await?;
    let input = serde_json::json!({"path": canonical}).to_string();
    let tool = lifecycle::Tool {
        identity: lifecycle::identity(&checked),
        name: "edit",
        cwd,
        arguments: &input,
    };
    let reserve = jobs::reserve(registry);
    let paths = std::slice::from_ref(&canonical);
    let access = lifecycle::check(reserve, handlers, tool, paths)
        .await
        .map_err(Error::Denied)?;
    let mut reads = lifecycle::inputs(access);
    reads.pop().ok_or(Error::Registry)?.map_err(Error::Denied)?;
    let previews = jobs::previews(registry);
    let report = crate::ast_edit::execute(request, canonical, previews, limit).await?;
    Ok(report)
}

pub async fn edit_checked(
    checked: lifecycle::Checked<'_>,
    operation: edit::Operation,
    registry: &jobs::Registry,
    handlers: Option<&Path>,
) -> Result<edit::Applied, Error> {
    let arguments = lifecycle::arguments(&checked);
    let limit = operation.limit;
    let edit = match operation.method {
        edit::Method::Ast => {
            return structural_edit(checked, registry, handlers, limit).await;
        }
        edit::Method::Exact => edit::parse_exact(arguments)?,
        edit::Method::Hashline => edit::parse_hashline(arguments)?,
        edit::Method::Patch => {
            let request = serde_json::from_str(arguments)?;
            let plan = patch::parse(&request, limit)?;
            let cwd = lifecycle::directory(&checked);
            let inputs = patch::permissions(&plan);
            let calls = inputs
                .iter()
                .map(|(tool, input)| Tool {
                    identity: lifecycle::identity(&checked),
                    name: tool,
                    cwd,
                    arguments: input,
                })
                .collect::<Vec<_>>();
            let reserve = jobs::reserve(registry);
            let decisions = lifecycle::batch(reserve, handlers, &calls)
                .await
                .map_err(Error::Denied)?;
            for decision in decisions {
                decision.map_err(Error::Denied)?;
            }
            let base = cwd.map(Path::to_owned);
            let result = tokio::task::spawn_blocking(move || {
                let directory = base.as_deref();
                patch::apply(&plan, directory)
            })
            .await??;
            return Ok(result);
        }
    };
    let workspace = lifecycle::directory(&checked).map(Path::to_owned);
    let result = tokio::task::spawn_blocking(move || {
        let directory = workspace.as_deref();
        crate::edit::apply_in(&edit, directory, limit)
    })
    .await??;
    Ok(result)
}

pub async fn write_checked(checked: lifecycle::Checked<'_>) -> Result<String, Error> {
    let input = lifecycle::arguments(&checked);
    let mut arguments: Write = serde_json::from_str(input)?;
    let cwd = lifecycle::directory(&checked);
    arguments.path = resolve(cwd, arguments.path);
    tokio::task::spawn_blocking(move || write_file(&arguments)).await?
}

async fn track<T, E>(
    progress: &Progress,
    index: usize,
    invocation: Option<Box<operation::Invocation>>,
    task: impl Future<Output = Result<T, E>>,
) -> Result<Result<T, E>, Error> {
    let now = std::time::Instant::now();
    let started = Operation::Running(now, invocation);
    progress.send((index, started.clone()))?;
    let result = task.await;
    let outcome = result.as_ref().map_or(Outcome::Error, |_| Outcome::Success);
    let settled = operation::settle(started, outcome);
    progress.send((index, settled))?;
    Ok(result)
}

async fn load(
    path: &Path,
    query: crate::log_read::Query,
    strategy: Strategy,
) -> Result<Input, Error> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut file = open_file(&path, false)?;
        let filtered = query != crate::log_read::Query::default();
        if let Some(image) = images::read(&mut file, &path, filtered)? {
            let input = Input::Image(image);
            return Ok(input);
        }
        let name = path.display().to_string();
        let text = crate::log_read::file(file, name, &query, strategy)?;
        let input = Input::Text(text);
        Ok(input)
    })
    .await?
}

pub async fn read_observed(
    arguments: &str,
    cwd: Option<&Path>,
    observer: Option<&crate::experiment::Recorder>,
    call: &str,
    registry: Option<&jobs::Registry>,
) -> Result<String, Error> {
    read_input(arguments, cwd, observer, call, registry)
        .await
        .map(images::display)
}

fn identity<'call>(
    registry: Option<&'call jobs::Registry>,
    call: &'call str,
) -> lifecycle::Identity<'call> {
    match registry {
        Some(registry) => {
            let id = (!call.is_empty()).then_some(call);
            jobs::identity(registry, id)
        }
        None => lifecycle::UNATTACHED,
    }
}

async fn read_input(
    arguments: &str,
    cwd: Option<&Path>,
    observer: Option<&crate::experiment::Recorder>,
    call: &str,
    registry: Option<&jobs::Registry>,
) -> Result<Input, Error> {
    let tool = Tool {
        identity: identity(registry, call),
        arguments,
        cwd,
        name: "read",
    };
    let checked = check(registry, None, tool, &[]).await?;
    read_checked(checked, observer, call, registry, Strategy::All).await
}

pub async fn read_checked(
    checked: lifecycle::Checked<'_>,
    observer: Option<&crate::experiment::Recorder>,
    call: &str,
    registry: Option<&jobs::Registry>,
    strategy: Strategy,
) -> Result<Input, Error> {
    let raw = lifecycle::arguments(&checked);
    let cwd = lifecycle::directory(&checked);
    let arguments: Read = serde_json::from_str(raw)?;
    source(arguments, cwd, observer, call, registry, strategy).await
}

async fn source(
    arguments: Read,
    cwd: Option<&Path>,
    observer: Option<&crate::experiment::Recorder>,
    call: &str,
    registry: Option<&jobs::Registry>,
    strategy: Strategy,
) -> Result<Input, Error> {
    if let Some(path) = arguments.path.to_str()
        && path.starts_with("job://")
    {
        let owner = registry.ok_or(command_output::Error::Missing)?;
        let logs = jobs::logs(owner, path).await?;
        let output = crate::log_read::read(logs, arguments.query).await?;
        let input = Input::Text(output);
        return Ok(input);
    }
    let path = resolve(cwd, arguments.path);
    let input = load(&path, arguments.query, strategy).await?;
    if let Input::Text(text) = &input {
        crate::experiment::read(observer, call, &path, text).await;
    }
    Ok(input)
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
        identity: identity(registry, call),
        arguments,
        cwd,
        name: "codemode",
    };
    let paths = code_paths(arguments)?;
    let checked = check(registry, None, tool, &paths).await?;
    read_only(checked, progress, observer, call, registry).await
}

async fn read_only(
    checked: lifecycle::Checked<'_>,
    progress: &Progress,
    observer: Option<&crate::experiment::Recorder>,
    call: &str,
    registry: Option<&jobs::Registry>,
) -> Result<String, Error> {
    let cwd = lifecycle::directory(&checked);
    let invoke = |_, arguments: String| async move {
        read_input(&arguments, cwd, observer, call, registry)
            .await
            .map(|input| match input {
                Input::Text(text) => javascript::Output::Text(text),
                Input::Image(image) => javascript::Output::Json(serde_json::json!(image)),
            })
            .map_err(|error| error.to_string())
    };
    let read = crate::script_catalog::read();
    let access = javascript::Access {
        enabled: vec![read],
        invoke,
        scripts: None,
        store: crate::javascript_store::Store::default(),
    };
    let report = code_checked(
        checked,
        progress,
        observer,
        call,
        registry,
        access,
        Strategy::All,
    )
    .await?;
    let output = images::details(&report.text, &report.images);
    Ok(output)
}

fn limits(code: &Code) -> Result<(code_budget::Preview, std::time::Duration), Error> {
    let preview = code_budget::preview(code.max_output_bytes).map_err(Error::Code)?;
    let limit = code_budget::execution(code.timeout_ms).map_err(Error::Code)?;
    if code.source.len() > 0x0001_0000 {
        let error = Error::Code("expected up to 65536 source bytes");
        return Err(error);
    }
    Ok((preview, limit))
}

fn preload_requests(sources: Vec<Source>) -> (Vec<String>, Vec<Read>) {
    let requests = sources.into_iter().map(|source| match source {
        Source::Path(path) => Read {
            path,
            query: crate::log_read::Query::default(),
        },
        Source::Query(query) => query,
    });
    requests
        .map(|request| (request.path.display().to_string(), request))
        .unzip()
}

pub async fn code_checked<R, F>(
    checked: lifecycle::Checked<'_>,
    progress: &Progress,
    observer: Option<&crate::experiment::Recorder>,
    call: &str,
    registry: Option<&jobs::Registry>,
    access: javascript::Access<R>,
    strategy: Strategy,
) -> Result<Report, Error>
where
    R: Fn(javascript::Tool, String) -> F + Send + Sync,
    F: Future<Output = Result<javascript::Output, String>> + Send,
{
    let raw = lifecycle::arguments(&checked);
    let cwd = lifecycle::directory(&checked);
    let submission: Request = serde_json::from_str(raw)?;
    let first = match &submission {
        Request::Run(code) => code.paths.len() + 1,
        Request::Control(_) => 1,
    };
    let next = std::sync::atomic::AtomicUsize::new(first);
    let invoke = |tool: javascript::Tool, arguments: String| {
        let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nested = Box::new(operation::Invocation {
            name: tool.name.clone(),
            arguments: arguments.clone(),
        });
        let invocation = Some(nested);
        let task = (access.invoke)(tool, arguments);
        async move {
            track(progress, index, invocation, task)
                .await
                .map_err(|error| error.to_string())?
        }
    };
    let access = javascript::Access {
        invoke,
        enabled: access.enabled,
        scripts: access.scripts,
        store: access.store,
    };
    let code = match submission {
        Request::Run(code) => code,
        Request::Control(control) => {
            let scripts = access.scripts.as_ref();
            let mut preview = code_budget::preview(None).map_err(Error::Code)?;
            let task = javascript::control(scripts, control, &mut preview, access.invoke);
            let result = track(progress, 0, None, task)
                .await?
                .map_err(|error| script_error(&error));
            let report = String::new();
            return code_report(result, report, preview, registry).await;
        }
    };
    let (preview, limit) = limits(&code)?;
    let decisions = lifecycle::inputs(checked);
    if decisions.len() != code.paths.len() {
        let error = Error::Code("missing input checks");
        return Err(error);
    }
    let denied = !decisions.is_empty() && decisions.iter().all(Result::is_err);
    let (paths, requests) = preload_requests(code.paths);
    let reads =
        requests
            .into_iter()
            .zip(decisions)
            .enumerate()
            .map(|(index, (request, decision))| {
                let task = async move {
                    decision.map_err(Error::Denied)?;
                    source(request, cwd, observer, call, registry, strategy).await
                };
                track(progress, index, None, task)
            });
    let results = futures_util::stream::iter(reads).buffered(8);
    tokio::pin!(results);
    let mut preloaded = 0;
    let mut image_bytes = 0;
    let mut files = Vec::new();
    let mut report = String::new();
    while let Some(result) = results.next().await {
        match result? {
            Ok(input) => {
                match &input {
                    Input::Text(text) => preloaded += text.len(),
                    Input::Image(image) => image_bytes = images::preload(image, image_bytes)?,
                }
                if preloaded > 16 * 1024 * 1024 {
                    let error = Error::Code("preloaded text exceeds 16 MiB");
                    return Err(error);
                }
                let loaded = Some(input);
                files.push(loaded);
            }
            Err(error) => {
                let number = files.len() + 1;
                let notice = format!("File {number}: {error}\n");
                report.push_str(&notice);
                files.push(None);
            }
        }
    }
    if denied {
        let message = code_budget::render(preview, report, registry).await?;
        let error = Error::Denied(message);
        return Err(error);
    }
    let script = files.len();
    let evaluation = evaluate(code.source, limit, files, paths, preview, access);
    let result = track(progress, script, None, evaluation).await?;
    code_report(result, report, preview, registry).await
}

fn script_error(error: &javascript::Error) -> Error {
    Error::Evaluation(format!("Code Mode: JavaScript: {error}"))
}

async fn code_report(
    result: Result<Report, Error>,
    mut report: String,
    preview: code_budget::Preview,
    registry: Option<&jobs::Registry>,
) -> Result<Report, Error> {
    match result {
        Ok(mut output) => {
            report.push_str(&output.text);
            output.text = code_budget::render(preview, report, registry).await?;
            Ok(output)
        }
        Err(error) => {
            let mut message = error.to_string();
            if !report.is_empty() {
                message.push('\n');
                message.push_str(&report);
            }
            let output = code_budget::render(preview, message, registry).await?;
            let failure = Error::Evaluation(output);
            Err(failure)
        }
    }
}

async fn evaluate<R, F>(
    source: String,
    limit: std::time::Duration,
    files: Vec<Option<Input>>,
    paths: Vec<String>,
    preview: code_budget::Preview,
    access: javascript::Access<R>,
) -> Result<Report, Error>
where
    R: Fn(javascript::Tool, String) -> F + Send + Sync,
    F: Future<Output = Result<javascript::Output, String>> + Send,
{
    let inputs = files
        .into_iter()
        .map(|file| file.map(images::value))
        .collect();
    javascript::run(source, limit, inputs, paths, preview, access)
        .await
        .map_err(|error| script_error(&error))
}
