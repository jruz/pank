use crate::{bounded, hooks, modules::Extension};
use rmcp::transport::TokioChildProcess;
use std::{io, path, process};
use tokio::{io::AsyncReadExt as _, sync::oneshot};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Arguments(#[from] serde_json::Error),
    #[error("Shell cancelled")]
    Cancelled,
    #[error(transparent)]
    Integer(#[from] std::num::TryFromIntError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Output(#[from] bounded::Error),
    #[error("Shell did not provide a process ID or output pipe")]
    Process,
    #[error(transparent)]
    Signal(#[from] nix::errno::Errno),
    #[error(transparent)]
    Task(#[from] tokio::task::JoinError),
    #[error("Command timed out after {0}s")]
    Timeout(u64),
    #[error("Invalid agent.scm command-timeout")]
    TimeoutPolicy,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shell {
    pub command: String,
    #[serde(default, deserialize_with = "explicit_timeout")]
    pub timeout: Option<u64>,
}

pub async fn capture<R>(reader: R) -> Result<String, Error>
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut bytes = Vec::new();
    reader
        .take(bounded::LIMIT + 1)
        .read_to_end(&mut bytes)
        .await?;
    let text = bounded::text(&bytes)?;
    Ok(text)
}

pub fn spawn(command: &mut tokio::process::Command) -> io::Result<tokio::process::Child> {
    command.spawn()
}

pub fn server(
    command: &str,
    arguments: &[String],
    variables: Vec<(String, String)>,
) -> io::Result<(TokioChildProcess, tokio::process::ChildStderr)> {
    let mut program = tokio::process::Command::new(command);
    program.args(arguments).envs(variables).kill_on_drop(true);
    let piped = process::Stdio::piped();
    let (transport, stderr) = TokioChildProcess::builder(program).stderr(piped).spawn()?;
    let errors = stderr.ok_or_else(|| io::Error::other("process pipe unavailable"))?;
    Ok((transport, errors))
}

pub fn launch(script: &str) -> io::Result<tokio::process::Child> {
    launch_in(script, None)
}

pub fn launch_in(script: &str, cwd: Option<&path::Path>) -> io::Result<tokio::process::Child> {
    launch_bash(script, cwd, false)
}

pub fn launch_bash(
    script: &str,
    cwd: Option<&path::Path>,
    interactive: bool,
) -> io::Result<tokio::process::Child> {
    let mut command = tokio::process::Command::new("bash");
    command.args(["--noprofile", "--norc", "-c", script]);
    launch_process(command, cwd, interactive)
}

pub fn launch_process(
    mut command: tokio::process::Command,
    cwd: Option<&path::Path>,
    interactive: bool,
) -> io::Result<tokio::process::Child> {
    if let Some(directory) = cwd {
        command.current_dir(directory);
    }
    let stdin = if interactive {
        process::Stdio::piped()
    } else {
        process::Stdio::null()
    };
    let stdout = process::Stdio::piped();
    let stderr = process::Stdio::piped();
    command
        .stdin(stdin)
        .stdout(stdout)
        .stderr(stderr)
        .process_group(0)
        .kill_on_drop(true);
    spawn(&mut command)
}

pub async fn supervise<T, Read>(
    mut child: tokio::process::Child,
    input: Option<std::sync::Arc<tokio::process::ChildStdin>>,
    cancelled: oneshot::Receiver<()>,
    timeout: u64,
    read: Read,
) -> Result<(T, process::ExitStatus), Error>
where
    Read: AsyncFnOnce(tokio::process::ChildStdout, tokio::process::ChildStderr) -> Result<T, Error>,
{
    let id = child.id().ok_or(Error::Process)?;
    let raw = i32::try_from(id)?;
    let group = nix::unistd::Pid::from_raw(raw);
    let stdout = child.stdout.take().ok_or(Error::Process)?;
    let stderr = child.stderr.take().ok_or(Error::Process)?;
    let result = {
        let completion = async {
            tokio::try_join!(read(stdout, stderr), async {
                let status = child.wait().await?;
                drop(input);
                Ok::<_, Error>(status)
            })
        };
        let duration = std::time::Duration::from_secs(timeout);
        tokio::select! {
            biased;
            _result = cancelled => Err(Error::Cancelled),
            () = tokio::time::sleep(duration), if timeout != 0 => Err(Error::Timeout(timeout)),
            result = completion => result,
        }
    };
    match nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGKILL) {
        Ok(()) | Err(nix::errno::Errno::ESRCH) => {}
        Err(error) => {
            let failure = Error::Signal(error);
            return Err(failure);
        }
    }
    child.wait().await?;
    result
}

pub fn explicit_timeout<'de, D>(input: D) -> Result<Option<u64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let seconds = serde::Deserialize::deserialize(input)?;
    let supplied = Some(seconds);
    Ok(supplied)
}

pub async fn command_timeout(
    file: Option<&path::Path>,
    seconds: Option<u64>,
) -> Result<u64, Error> {
    if let Some(timeout) = seconds {
        return Ok(timeout);
    }
    let Ok(Some(value)) = hooks::policy(file, Extension::Agent, "command-timeout", &[]).await
    else {
        return Err(Error::TimeoutPolicy);
    };
    let configured = serde_json::from_str(&value)?;
    Ok(configured)
}

pub async fn text(file: Option<&path::Path>, raw: &str) -> Result<String, Error> {
    let (text, _) = run(file, raw, None).await?;
    Ok(text)
}

pub async fn run(
    file: Option<&path::Path>,
    raw: &str,
    cwd: Option<&path::Path>,
) -> Result<(String, bool), Error> {
    let arguments: Shell = serde_json::from_str(raw)?;
    let timeout = command_timeout(file, arguments.timeout).await?;
    let child = launch_in(&arguments.command, cwd)?;
    let (cancel, cancelled) = oneshot::channel();
    let worker = supervise(child, None, cancelled, timeout, async |stdout, stderr| {
        tokio::try_join!(capture(stdout), capture(stderr))
    });
    let task = tokio::spawn(worker);
    let ((stdout, stderr), status) = task.await??;
    drop(cancel);
    let message = serde_json::json!({"status":status.code(),"stdout":stdout,"stderr":stderr});
    let output = message.to_string();
    Ok((output, status.success()))
}
