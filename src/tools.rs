use std::io::{Read as _, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::{fs, io, process};
use tokio::{io::AsyncReadExt as _, sync::oneshot};

const OUTPUT_LIMIT: u64 = 0x0001_0000;
const WRITE_LIMIT: usize = 0x0010_0000;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Arguments(#[from] serde_json::Error),
    #[error("Shell cancelled")]
    Cancelled,
    #[error("Code Mode: {0}")]
    Code(&'static str),
    #[error("Could not read the staged diff with git")]
    Diff,
    #[error(transparent)]
    Edit(#[from] crate::edit::Error),
    #[error(transparent)]
    Integer(#[from] std::num::TryFromIntError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("Expected a regular file")]
    NotFile,
    #[error("Tool output exceeds 65536 bytes")]
    OutputLimit,
    #[error("Shell did not provide a process ID or output pipe")]
    Process,
    #[error("Invalid tools.scm registry")]
    Registry,
    #[error(transparent)]
    Signal(#[from] nix::errno::Errno),
    #[error(transparent)]
    Task(#[from] tokio::task::JoinError),
    #[error("Command timed out after {0}s")]
    Timeout(u64),
    #[error("Invalid agent.scm command-timeout")]
    TimeoutPolicy,
    #[error("Unknown tool: {0}")]
    Unknown(String),
    #[error("Write exceeds 1048576 bytes")]
    WriteLimit,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Code {
    paths: Vec<String>,
    source: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Shell {
    command: String,
    #[serde(default, deserialize_with = "explicit_timeout")]
    timeout: Option<u64>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    path: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Write {
    content: String,
    path: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Capability {
    Codemode,
    Edit,
    Jobs,
    Preview,
    Read,
    Scheme,
    Selection,
    Shell,
    Usage,
    Write,
}

pub struct Registry {
    pub actions: std::collections::BTreeMap<String, Capability>,
    pub definitions: serde_json::Value,
}

pub async fn registry(path: Option<&std::path::Path>) -> Result<Registry, Error> {
    let source = crate::hooks::policy(path, crate::hooks::TOOLS, "tool-registry", &[]).await;
    let Ok(Some(json)) = source else {
        return Err(Error::Registry);
    };
    let entries: Vec<(Capability, serde_json::Value)> = serde_json::from_str(&json)?;
    let mut actions = std::collections::BTreeMap::new();
    let mut definitions = Vec::new();
    for (action, schema) in entries {
        let name = schema
            .get("name")
            .and_then(serde_json::Value::as_str)
            .filter(|field| !field.is_empty())
            .ok_or(Error::Registry)?;
        let key = name.to_owned();
        if actions.insert(key, action).is_some() {
            return Err(Error::Registry);
        }
        definitions.push(schema);
    }
    let definitions = serde_json::Value::Array(definitions);
    Ok(Registry {
        actions,
        definitions,
    })
}

fn open_file(value: &str, write: bool) -> Result<fs::File, Error> {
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

fn read_file(value: &str) -> Result<String, Error> {
    let file = open_file(value, false)?;
    let mut bytes = Vec::new();
    file.take(OUTPUT_LIMIT + 1).read_to_end(&mut bytes)?;
    bounded_text(&bytes)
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

fn bounded_text(bytes: &[u8]) -> Result<String, Error> {
    let bytes_len = bytes.len();
    if u64::try_from(bytes_len)? > OUTPUT_LIMIT {
        return Err(Error::OutputLimit);
    }
    let text = String::from_utf8_lossy(bytes).into_owned();
    let text_len = text.len();
    if u64::try_from(text_len)? > OUTPUT_LIMIT {
        return Err(Error::OutputLimit);
    }
    Ok(text)
}

async fn capture(reader: impl tokio::io::AsyncRead + Unpin) -> Result<String, Error> {
    let mut bytes = Vec::new();
    reader
        .take(OUTPUT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .await?;
    bounded_text(&bytes)
}

fn shell_command(script: &str) -> tokio::process::Command {
    let mut command = tokio::process::Command::new("/bin/sh");
    let stdin = process::Stdio::null();
    let stdout = process::Stdio::piped();
    let stderr = process::Stdio::piped();
    command
        .args(["-c", script])
        .stdin(stdin)
        .stdout(stdout)
        .stderr(stderr)
        .process_group(0)
        .kill_on_drop(true);
    command
}

async fn supervise<T>(
    mut child: tokio::process::Child,
    cancelled: oneshot::Receiver<()>,
    timeout: u64,
    read: impl AsyncFnOnce(tokio::process::ChildStdout, tokio::process::ChildStderr) -> Result<T, Error>,
) -> Result<(T, process::ExitStatus), Error> {
    let id = child.id().ok_or(Error::Process)?;
    let raw = i32::try_from(id)?;
    let group = nix::unistd::Pid::from_raw(raw);
    let stdout = child.stdout.take().ok_or(Error::Process)?;
    let stderr = child.stderr.take().ok_or(Error::Process)?;
    let result = {
        let completion = async {
            tokio::try_join!(read(stdout, stderr), async {
                Ok::<_, Error>(child.wait().await?)
            })
        };
        let duration = std::time::Duration::from_secs(timeout);
        tokio::select! {
            result = completion => result,
            _result = cancelled => Err(Error::Cancelled),
            () = tokio::time::sleep(duration), if timeout != 0 => Err(Error::Timeout(timeout)),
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
    file: Option<&std::path::Path>,
    seconds: Option<u64>,
) -> Result<u64, Error> {
    if let Some(timeout) = seconds {
        return Ok(timeout);
    }
    let Ok(Some(value)) =
        crate::hooks::policy(file, crate::runtime::AGENT, "command-timeout", &[]).await
    else {
        return Err(Error::TimeoutPolicy);
    };
    let configured = serde_json::from_str(&value)?;
    Ok(configured)
}

pub async fn shell(file: Option<&std::path::Path>, raw: &str) -> Result<String, Error> {
    let arguments: Shell = serde_json::from_str(raw)?;
    let timeout = command_timeout(file, arguments.timeout).await?;
    let mut command = shell_command(&arguments.command);
    let child = command.spawn()?;
    let (cancel, cancelled) = oneshot::channel();
    let worker = supervise(child, cancelled, timeout, async |stdout, stderr| {
        tokio::try_join!(capture(stdout), capture(stderr))
    });
    let task = tokio::spawn(worker);
    let ((stdout, stderr), status) = task.await??;
    drop(cancel);
    let message = serde_json::json!({"status":status.code(),"stdout":stdout,"stderr":stderr});
    let output = message.to_string();
    Ok(output)
}

#[tracing::instrument(skip_all)]
pub async fn execute(name: &str, arguments: &str) -> Result<String, Error> {
    match name {
        "edit" => {
            let edit = serde_json::from_str(arguments)?;
            let result = tokio::task::spawn_blocking(move || crate::edit::apply(&edit)).await??;
            Ok(result)
        }
        "codemode" => {
            let code = serde_json::from_str(arguments)?;
            codemode(code).await
        }
        "shell" => shell(None, arguments).await,
        "read" => {
            let arguments: Read = serde_json::from_str(arguments)?;
            tokio::task::spawn_blocking(move || read_file(&arguments.path)).await?
        }
        "write" => {
            let arguments = serde_json::from_str(arguments)?;
            tokio::task::spawn_blocking(move || write_file(&arguments)).await?
        }
        _ => {
            let value = name.to_owned();
            let failure = Error::Unknown(value);
            Err(failure)
        }
    }
}

// A fixed command, not shell text supplied by an extension or a model.
pub async fn staged_diff() -> Result<String, Error> {
    let mut command = tokio::process::Command::new("git");
    let stdin = process::Stdio::null();
    let stdout = process::Stdio::piped();
    let stderr = process::Stdio::null();
    let mut child = command
        .args([
            "diff",
            "--cached",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--",
        ])
        .stdin(stdin)
        .stdout(stdout)
        .stderr(stderr)
        .kill_on_drop(true)
        .spawn()?;
    let pipe = child.stdout.take().ok_or(Error::Process)?;
    let diff = capture(pipe).await?;
    if !child.wait().await?.success() {
        return Err(Error::Diff);
    }
    Ok(diff)
}

async fn drain_tail(
    mut reader: impl tokio::io::AsyncRead + Unpin,
    registry: &crate::jobs::Registry,
    id: u64,
) -> io::Result<()> {
    let mut bytes = [0_u8; 4096];
    loop {
        let size = reader.read(&mut bytes).await?;
        if size == 0 {
            break;
        }
        if let Some(chunk) = bytes.get(..size) {
            crate::jobs::append(registry, id, chunk).await;
        }
    }
    Ok(())
}

fn background_failure(error: &Error) -> String {
    if matches!(error, Error::Cancelled) {
        return "stopped".to_owned();
    }
    if matches!(error, Error::Timeout(_)) {
        return error.to_string();
    }
    format!("failed: {error}")
}

pub fn background(
    registry: &crate::jobs::Registry,
    id: u64,
    script: &str,
    timeout: u64,
    stopped: oneshot::Receiver<()>,
) -> Result<(), Error> {
    let child = shell_command(script).spawn()?;
    let registry = std::sync::Arc::clone(registry);
    let worker = tokio::spawn(async move {
        let result = supervise(child, stopped, timeout, async |stdout, stderr| {
            tokio::try_join!(
                drain_tail(stdout, &registry, id),
                drain_tail(stderr, &registry, id)
            )?;
            Ok(())
        })
        .await;
        let outcome = match result {
            Ok(((), status)) => status.to_string(),
            Err(error) => background_failure(&error),
        };
        crate::jobs::finish(&registry, id, outcome).await;
    });
    drop(worker);
    Ok(())
}

async fn codemode(code: Code) -> Result<String, Error> {
    if code.paths.len() > 8 || code.source.len() > 0x0001_0000 {
        let error = Error::Code("expected up to eight paths and 65536 source bytes");
        return Err(error);
    }
    let reads = code
        .paths
        .into_iter()
        .map(|path| tokio::task::spawn_blocking(move || read_file(&path)));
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
    let text = crate::hooks::code(code.source, files)
        .await
        .map_err(Error::Code)?;
    report.push_str(&text);
    let bytes = report.as_bytes();
    bounded_text(bytes)
}
