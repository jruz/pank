use crate::{
    config, gleam_session,
    hooks::{self, Reserve},
    modules::{self, Extension},
    shell,
};
use futures_util::{StreamExt as _, stream};
use pank_gleam::contracts::{
    self, Feature,
    lifecycle::{HookEvent, HookOutput, Judgment, LIFECYCLE, Plan, Reply, Request},
};
use std::{
    io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::OnceLock,
    time::Duration,
};
use tokio::{io::AsyncWriteExt as _, sync::Mutex};

const CONCURRENT: usize = 8;

pub const UNATTACHED: Identity<'static> = Identity {
    session: None,
    call: None,
};

static CACHE: OnceLock<Mutex<Option<Cached>>> = OnceLock::new();

pub type Decision = Result<bool, String>;
type Verdict = Result<bool, Error>;

struct Cached {
    feature: Feature<Request, Reply>,
    source: String,
}

#[derive(Clone, Copy)]
pub struct Identity<'call> {
    pub call: Option<&'call str>,
    pub session: Option<&'call str>,
}

#[derive(Clone, Copy)]
pub struct Tool<'call> {
    pub arguments: &'call str,
    pub cwd: Option<&'call Path>,
    pub identity: Identity<'call>,
    pub name: &'call str,
}

pub struct Checked<'call>(Tool<'call>, Vec<Decision>);

pub struct Approved {
    arguments: String,
    call: Option<String>,
    cwd: Option<PathBuf>,
    name: String,
    session: Option<String>,
}

#[derive(Clone, Copy)]
pub struct Call<'call> {
    pub arguments: Option<&'call str>,
    pub cwd: Option<&'call Path>,
    pub identity: Identity<'call>,
    pub tool: &'call str,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Denied(String),
    #[error("{0}")]
    Execution(String),
    #[error(transparent)]
    Home(#[from] std::env::VarError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("lifecycle.gleam: {0}")]
    Policy(String),
    #[error(transparent)]
    Process(#[from] shell::Error),
    #[error("hook timed out after {seconds}s: {source}")]
    TimedOut {
        seconds: u64,
        #[source]
        source: tokio::time::error::Elapsed,
    },
    #[error("{0}")]
    Warning(String),
}

pub fn checked(approved: &Approved) -> Checked<'_> {
    let tool = Tool {
        identity: Identity {
            session: approved.session.as_deref(),
            call: approved.call.as_deref(),
        },
        arguments: &approved.arguments,
        cwd: approved.cwd.as_deref(),
        name: &approved.name,
    };
    let inputs = Vec::new();
    Checked(tool, inputs)
}

pub async fn batch(
    reserve: &Reserve,
    file: Option<&Path>,
    tools: &[Tool<'_>],
) -> Result<Vec<Result<Approved, String>>, String> {
    let calls = tools
        .iter()
        .map(|tool| Call {
            identity: tool.identity,
            arguments: Some(tool.arguments),
            cwd: tool.cwd,
            tool: tool.name,
        })
        .collect::<Vec<_>>();
    let decisions = approve(reserve, file, &calls).await?;
    let approved = tools
        .iter()
        .zip(decisions)
        .map(|(tool, decision)| {
            decision?;
            let approval = Approved {
                session: tool.identity.session.map(str::to_owned),
                call: tool.identity.call.map(str::to_owned),
                arguments: tool.arguments.to_owned(),
                cwd: tool.cwd.map(Path::to_owned),
                name: tool.name.to_owned(),
            };
            Ok(approval)
        })
        .collect();
    Ok(approved)
}

pub const fn identity<'call>(checked: &Checked<'call>) -> Identity<'call> {
    checked.0.identity
}

pub const fn arguments<'call>(checked: &Checked<'call>) -> &'call str {
    checked.0.arguments
}

pub const fn directory<'call>(checked: &Checked<'call>) -> Option<&'call Path> {
    checked.0.cwd
}

pub const fn tool<'call>(checked: &Checked<'call>) -> &'call str {
    checked.0.name
}

async fn policy_source(source: Option<&Path>) -> io::Result<String> {
    let name = modules::file(Extension::Lifecycle);
    if let Some(path) = config::gleam(name) {
        return crate::local_text::read(path).await;
    }
    if config::discover()
        && let Some(path) = source
    {
        let module = path.with_file_name(name);
        if let Some(text) = config::optional(&module).await? {
            return Ok(text);
        }
    }
    let bundled = modules::source(Extension::Lifecycle).to_owned();
    Ok(bundled)
}

fn cache() -> &'static Mutex<Option<Cached>> {
    CACHE.get_or_init(|| Mutex::new(None))
}

async fn load_feature(source: Option<&Path>) -> Result<Cached, Error> {
    let code = policy_source(source).await?;
    let mut slot = cache().lock().await;
    if let Some(cached) = slot.take()
        && cached.source == code
    {
        return Ok(cached);
    }
    drop(slot);
    let mut session = gleam_session::current()?;
    let feature = contracts::load(&mut session, &LIFECYCLE, &code)
        .await
        .map_err(|error| {
            let reason = error.to_string();
            Error::Policy(reason)
        })?;
    Ok(Cached {
        feature,
        source: code,
    })
}

async fn keep_feature(cached: Cached) {
    *cache().lock().await = Some(cached);
}

async fn executable(directories: &[String], program: &str) -> Result<Option<PathBuf>, Error> {
    for directory in directories {
        let root = match directory.strip_prefix("~/") {
            Some(relative) => config::home()?.join(relative),
            None => config::directory()?.join(directory),
        };
        if tokio::fs::try_exists(&root).await? {
            let candidate = root.join(program);
            let file = std::path::absolute(candidate)?;
            let selected = Some(file);
            return Ok(selected);
        }
    }
    Ok(None)
}

async fn invoke(
    arguments: &[String],
    file: &Path,
    input: &[u8],
    cwd: &Path,
) -> Result<String, Error> {
    let mut process = tokio::process::Command::new(file);
    let input_pipe = Stdio::piped();
    let output_pipe = Stdio::piped();
    let error_pipe = Stdio::piped();
    process
        .args(arguments)
        .current_dir(cwd)
        .stdin(input_pipe)
        .stdout(output_pipe)
        .stderr(error_pipe)
        .kill_on_drop(true);
    let mut child = shell::spawn(&mut process)?;
    let mut stdin = child.stdin.take().ok_or(shell::Error::Process)?;
    let stdout = child.stdout.take().ok_or(shell::Error::Process)?;
    let stderr = child.stderr.take().ok_or(shell::Error::Process)?;
    let write = async move {
        stdin.write_all(input).await?;
        drop(stdin);
        Ok::<(), shell::Error>(())
    };
    let ((), output, diagnostic) =
        tokio::try_join!(write, shell::capture(stdout), shell::capture(stderr))?;
    let status = child.wait().await?;
    if !status.success() {
        let reason = format!("{status}: {}", diagnostic.trim());
        let error = Error::Execution(reason);
        return Err(error);
    }
    Ok(output)
}

async fn respond(plan: Plan, call: Call<'_>) -> Result<Option<String>, Error> {
    let Plan::Run {
        directories,
        program,
        arguments,
        timeout_seconds,
        tool,
    } = plan
    else {
        return Ok(None);
    };
    let Some(binary) = executable(&directories, &program).await? else {
        return Ok(None);
    };
    let cwd = std::env::current_dir()?;
    let workspace = match call.cwd {
        Some(path) => cwd.join(path),
        None => cwd,
    };
    let input = match call.arguments {
        Some(text) => {
            let value: serde_json::Value = serde_json::from_str(text)?;
            let payload = serde_json::json!({
                "toolName": tool,
                "input": value,
                "cwd": workspace,
                "sessionId": call.identity.session,
                "toolCallId": call.identity.call,
            });
            serde_json::to_vec(&payload)?
        }
        None => Vec::new(),
    };
    let task = invoke(&arguments, &binary, &input, &workspace);
    let timeout = Duration::from_secs(timeout_seconds);
    let response = tokio::time::timeout(timeout, task)
        .await
        .map_err(|source| Error::TimedOut {
            seconds: timeout_seconds,
            source,
        })??;
    let text = response.trim().to_owned();
    let output = Some(text);
    Ok(output)
}

fn parse_output(event: &HookEvent, raw: &str) -> HookOutput {
    if raw.is_empty() {
        return HookOutput::Empty;
    }
    if matches!(event, HookEvent::Tool(_)) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
            let text = raw.to_owned();
            return HookOutput::Malformed(text);
        };
        let Some(block) = value.get("block").and_then(serde_json::Value::as_bool) else {
            let text = raw.to_owned();
            return HookOutput::Malformed(text);
        };
        if !block {
            return HookOutput::ToolDecision {
                block: false,
                reason: String::new(),
            };
        }
        let Some(reason) = value.get("reason").and_then(serde_json::Value::as_str) else {
            let text = raw.to_owned();
            return HookOutput::Malformed(text);
        };
        return HookOutput::ToolDecision {
            block: true,
            reason: reason.to_owned(),
        };
    }
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(raw)
        && value.get("status").and_then(serde_json::Value::as_str) == Some("warning")
        && let Some(reason) = value.get("reason").and_then(serde_json::Value::as_str)
    {
        let text = reason.to_owned();
        return HookOutput::StatusWarning(text);
    }
    let text = raw.to_owned();
    HookOutput::Plain(text)
}

fn hook_event(name: &str, tool: &str) -> HookEvent {
    match name {
        "on_input" => HookEvent::Input,
        "on_stop" => HookEvent::Stop,
        _ => {
            let target = tool.to_owned();
            HookEvent::Tool(target)
        }
    }
}

fn judgment(answer: Judgment) -> Verdict {
    match answer {
        Judgment::Allow => Ok(true),
        Judgment::Deny(reason) => {
            let error = Error::Denied(reason);
            Err(error)
        }
        Judgment::Warn(message) => {
            let error = Error::Warning(message);
            Err(error)
        }
    }
}

async fn consult(
    source: Option<&Path>,
    event: &str,
    calls: &[Call<'_>],
) -> Result<Vec<Verdict>, Error> {
    let mut cached = load_feature(source).await?;
    let total = calls.len();
    let mut events = Vec::with_capacity(total);
    let mut plans = Vec::with_capacity(total);
    for call in calls {
        let kind = hook_event(event, call.tool);
        let cloned = kind.clone();
        let command_request = Request::Command(cloned);
        let reply = contracts::request(&mut cached.feature, command_request)
            .await
            .map_err(|error| {
                let reason = error.to_string();
                Error::Policy(reason)
            })?;
        let Reply::Command(plan) = reply else {
            let reason = "unexpected reply for command".into();
            let error = Error::Policy(reason);
            return Err(error);
        };
        events.push(kind);
        plans.push(plan);
    }
    let programs = plans
        .into_iter()
        .zip(calls)
        .map(|(plan, call)| respond(plan, *call))
        .collect::<Vec<_>>();
    let mut responses = stream::iter(programs).buffered(CONCURRENT);
    let mut verdicts = Vec::with_capacity(total);
    let mut kinds = events.into_iter();
    while let Some(response) = responses.next().await {
        let kind = kinds.next().ok_or_else(|| {
            let reason = "missing hook event".into();
            Error::Policy(reason)
        })?;
        let verdict = match response {
            Err(error) => Err(error),
            Ok(None) => Ok(false),
            Ok(Some(raw)) => {
                let output = parse_output(&kind, &raw);
                let request = Request::Result {
                    event: kind,
                    output,
                };
                let reply = contracts::request(&mut cached.feature, request)
                    .await
                    .map_err(|error| {
                        let reason = error.to_string();
                        Error::Policy(reason)
                    })?;
                let Reply::Result(decision) = reply else {
                    let reason = "unexpected reply for result".into();
                    let error = Error::Policy(reason);
                    return Err(error);
                };
                judgment(decision)
            }
        };
        verdicts.push(verdict);
    }
    keep_feature(cached).await;
    Ok(verdicts)
}

fn denial(error: &Error) -> String {
    format!("on_tool: {error}")
}

pub async fn approve(
    reserve: &Reserve,
    file: Option<&Path>,
    calls: &[Call<'_>],
) -> Result<Vec<Decision>, String> {
    let task = consult(file, "on_tool", calls);
    let activity = hooks::activity(reserve);
    let results = crate::hook_activity::track(activity, "on_tool", task)
        .await
        .map_err(|error| denial(&error))?;
    let decisions = results
        .into_iter()
        .map(|result| result.map_err(|error| denial(&error)))
        .collect();
    Ok(decisions)
}

pub fn inputs(checked: Checked<'_>) -> Vec<Decision> {
    checked.1
}

pub async fn check<'call>(
    reserve: &Reserve,
    file: Option<&Path>,
    call: Tool<'call>,
    reads: &[PathBuf],
) -> Result<Checked<'call>, String> {
    let inputs = reads
        .iter()
        .map(|path| serde_json::json!({"path": path}).to_string())
        .collect::<Vec<_>>();
    let mut calls = vec![Call {
        identity: call.identity,
        arguments: Some(call.arguments),
        cwd: call.cwd,
        tool: call.name,
    }];
    let read_calls = inputs.iter().map(|input| Call {
        identity: call.identity,
        arguments: Some(input),
        cwd: call.cwd,
        tool: "read",
    });
    calls.extend(read_calls);
    let mut decisions = approve(reserve, file, &calls).await?.into_iter();
    decisions.next().ok_or("missing tool decision")??;
    let permissions = decisions.collect();
    let checked = Checked(call, permissions);
    Ok(checked)
}

pub async fn notify(reserve: &Reserve, file: &Path, event: &'static str) -> Verdict {
    let call = Call {
        identity: UNATTACHED,
        arguments: None,
        cwd: None,
        tool: "",
    };
    let source = Some(file);
    let calls = [call];
    let task = consult(source, event, &calls);
    let activity = hooks::activity(reserve);
    let mut results = crate::hook_activity::track(activity, event, task).await?;
    let reason = "missing hook decision".into();
    let missing = Error::Policy(reason);
    results.pop().ok_or(missing)?
}
