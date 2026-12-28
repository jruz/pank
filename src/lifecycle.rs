use crate::{
    config,
    hooks::{self, Reserve},
    modules::Extension,
    shell,
};
use futures_util::{StreamExt as _, stream};
use std::{
    io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::io::AsyncWriteExt as _;

const CONCURRENT: usize = 8;

type Rejection = (usize, Error);

#[derive(Clone, Copy)]
pub struct Tool<'call> {
    pub arguments: &'call str,
    pub cwd: Option<&'call Path>,
    pub name: &'call str,
}

pub struct Checked<'call>(Tool<'call>);

#[derive(Clone, Copy)]
pub struct Call<'call> {
    pub arguments: Option<&'call str>,
    pub cwd: Option<&'call Path>,
    pub tool: &'call str,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    arguments: Vec<String>,
    directories: Vec<String>,
    program: String,
    timeout: u64,
    tool: String,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Feedback(String),
    #[error(transparent)]
    Home(#[from] std::env::VarError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("lifecycle.scm: {0}")]
    Policy(&'static str),
    #[error(transparent)]
    Process(#[from] shell::Error),
    #[error("hook timed out")]
    Timeout(#[from] tokio::time::error::Elapsed),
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

async fn executable(command: &Command) -> Result<Option<PathBuf>, Error> {
    for directory in &command.directories {
        let root = match directory.strip_prefix("~/") {
            Some(relative) => config::instruction_roots()?.0.join(relative),
            None => config::directory()?.join(directory),
        };
        if tokio::fs::try_exists(&root).await? {
            let program = root.join(&command.program);
            let file = std::path::absolute(program)?;
            let selected = Some(file);
            return Ok(selected);
        }
    }
    Ok(None)
}

async fn invoke(command: &Command, file: &Path, input: &[u8], cwd: &Path) -> Result<String, Error> {
    let mut process = tokio::process::Command::new(file);
    let input_pipe = Stdio::piped();
    let output_pipe = Stdio::piped();
    let error_pipe = Stdio::piped();
    process
        .args(&command.arguments)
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
        let error = Error::Feedback(reason);
        return Err(error);
    }
    Ok(output)
}

async fn respond(
    plan: Result<Option<String>, &'static str>,
    call: Call<'_>,
) -> Result<Option<String>, Error> {
    let Some(raw) = plan.map_err(Error::Policy)? else {
        return Ok(None);
    };
    let command = serde_json::from_str::<Command>(&raw)?;
    let Some(program) = executable(&command).await? else {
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
            let payload =
                serde_json::json!({"toolName":command.tool,"input":value,"cwd":workspace});
            serde_json::to_vec(&payload)?
        }
        None => Vec::new(),
    };
    let task = invoke(&command, &program, &input, &workspace);
    let timeout = Duration::from_secs(command.timeout);
    let response = tokio::time::timeout(timeout, task).await??;
    let text = response.trim().to_owned();
    let output = Some(text);
    Ok(output)
}

async fn consult(
    reserve: &Reserve,
    source: Option<&Path>,
    event: &str,
    calls: &[Call<'_>],
) -> Result<bool, Rejection> {
    let first = |reason| (0, Error::Policy(reason));
    let module = source.map(|path| path.with_file_name("lifecycle.scm"));
    let file = module.as_deref();
    let opened = hooks::open(reserve, file, Extension::Lifecycle)
        .await
        .map_err(first)?;
    let requests = calls
        .iter()
        .map(|call| vec![event.to_owned(), call.tool.to_owned()])
        .collect();
    let planned = hooks::ask(opened, "lifecycle-command", requests).await;
    let (mut session, plans) = planned.map_err(first)?;
    let mut programs = Vec::new();
    for (plan, call) in plans.into_iter().zip(calls) {
        let program = respond(plan, *call);
        programs.push(program);
    }
    let mut responses = stream::iter(programs).buffered(CONCURRENT).enumerate();
    let mut ran = false;
    while let Some((index, response)) = responses.next().await {
        let rejected = |error| (index, error);
        let Some(output) = response.map_err(rejected)? else {
            continue;
        };
        ran = true;
        let decision = vec![vec![event.to_owned(), output]];
        let judged = hooks::ask(session, "lifecycle-result", decision).await;
        let policy = |reason| (index, Error::Policy(reason));
        let (returned, reasons) = judged.map_err(policy)?;
        session = returned;
        for reason in reasons {
            let feedback = reason.map_err(policy)?;
            if let Some(text) = feedback {
                hooks::keep(reserve, session).await;
                let rejection = (index, Error::Feedback(text));
                return Err(rejection);
            }
        }
    }
    hooks::keep(reserve, session).await;
    Ok(ran)
}

pub async fn approve(
    reserve: &Reserve,
    file: Option<&Path>,
    calls: &[Call<'_>],
) -> Result<(), (usize, String)> {
    let task = consult(reserve, file, "on_tool", calls);
    let activity = hooks::activity(reserve);
    crate::hook_activity::track(activity, "on_tool", task)
        .await
        .map_err(|(index, error)| (index, format!("on_tool: {error}")))?;
    Ok(())
}

pub async fn check<'call>(
    reserve: &Reserve,
    file: Option<&Path>,
    call: Tool<'call>,
    reads: &[PathBuf],
) -> Result<Checked<'call>, String> {
    let inputs = reads
        .iter()
        .map(|path| serde_json::json!({"path":path}).to_string())
        .collect::<Vec<_>>();
    let mut calls = vec![Call {
        arguments: Some(call.arguments),
        cwd: call.cwd,
        tool: call.name,
    }];
    let read_calls = inputs.iter().map(|input| Call {
        arguments: Some(input),
        cwd: call.cwd,
        tool: "read",
    });
    calls.extend(read_calls);
    approve(reserve, file, &calls)
        .await
        .map_err(|(_, reason)| reason)?;
    let checked = Checked(call);
    Ok(checked)
}

pub async fn notify(reserve: &Reserve, file: &Path, event: &'static str) -> Result<bool, Error> {
    let call = Call {
        arguments: None,
        cwd: None,
        tool: "",
    };
    let source = Some(file);
    let calls = [call];
    let task = consult(reserve, source, event, &calls);
    let activity = hooks::activity(reserve);
    crate::hook_activity::track(activity, event, task)
        .await
        .map_err(|(_, error)| error)
}
