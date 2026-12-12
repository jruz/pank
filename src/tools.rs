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
    #[error(transparent)]
    Signal(#[from] nix::errno::Errno),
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
    paths: Vec<String>,
    source: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Shell {
    command: String,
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

#[must_use]
pub fn definitions() -> serde_json::Value {
    serde_json::json!([
        {"type":"function","name":"edit","description":"Atomically replace 1-64 exact text spans in one UTF-8 file up to 1 MiB. Each nonempty old must occur exactly once in the original. Spans cannot overlap. Use empty new to delete.","strict":true,"parameters":{"type":"object","properties":{"path":{"type":"string"},"edits":{"type":"array","items":{"type":"object","properties":{"old":{"type":"string"},"new":{"type":"string"}},"required":["old","new"],"additionalProperties":false}}},"required":["path","edits"],"additionalProperties":false}},
        {"type":"function","name":"codemode","description":"Read up to 8 paths concurrently (64 KiB each). Define a sandboxed Steel Scheme function (define (run a b) (string-append a b)) with one argument per path in order. Failed reads pass #f and report errors. Return only useful text (64 KiB, 2 seconds). No write or shell API. Use edit separately.","strict":true,"parameters":{"type":"object","properties":{"paths":{"type":"array","items":{"type":"string"}},"source":{"type":"string"}},"required":["paths","source"],"additionalProperties":false}},
        {"type":"function","name":"chat_preview","description":"Render an explicitly synthetic pipeline card for layout tests. Never queries CI.","strict":true,"parameters":{"type":"object","properties":{"state":{"type":"string","enum":["pending","running","failure","monitoring-error"]}},"required":["state"],"additionalProperties":false}},
        {"type":"function","name":"background","description":"Manage up to eight background shell jobs in this Pank process. start requires command; status and stop require id; list takes no additional fields. Start uses command and optional notify_on_exit:true. start_batch takes 1-8 commands, runs concurrently and sends one completion summary. Notifications reach the UI and next model request without starting a turn. Status includes the last 4096 bytes. Jobs stop on exit.","strict":false,"parameters":{"type":"object","properties":{"action":{"type":"string","enum":["start","start_batch","list","status","stop"]},"commands":{"type":"array","items":{"type":"string"}},"notify_on_exit":{"type":"boolean"},"id":{"type":"integer","minimum":1},"command":{"type":"string"}},"required":["action"],"additionalProperties":false}},
        {"type":"function","name":"usage_status","description":"Read the current context selection, estimated space remaining and per-request token counts for this turn, including this request. Cached tokens are a subset of input. -- means unavailable. Does not change the selection.","strict":true,"parameters":{"type":"object","properties":{},"required":[],"additionalProperties":false}},
        {"type":"function","name":"select_turn","description":"Reversibly change working context for the next request. Set include=false to omit a completed user turn with its replies and tool results, true to restore it verbatim. Full history is preserved.","strict":true,"parameters":{"type":"object","properties":{"turn":{"type":"integer","minimum":1},"include":{"type":"boolean"}},"required":["turn","include"],"additionalProperties":false}},
        {"type":"function","name":"shell","description":"Run a shell command from the current directory with the user environment. Maximum 65536 output bytes per stream.","strict":true,"parameters":{"type":"object","properties":{"command":{"type":"string"}},"required":["command"],"additionalProperties":false}},
        {"type":"function","name":"read","description":"Read a regular file by absolute or relative path, up to 65536 bytes.","strict":true,"parameters":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"],"additionalProperties":false}},
        {"type":"function","name":"write","description":"Write a regular file by absolute or relative path, up to 1048576 bytes. Parent directories must exist.","strict":true,"parameters":{"type":"object","properties":{"path":{"type":"string"},"content":{"type":"string"}},"required":["path","content"],"additionalProperties":false}}
    ])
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

async fn supervise(
    mut child: tokio::process::Child,
    cancelled: oneshot::Receiver<()>,
) -> Result<String, Error> {
    let id = child.id().ok_or(Error::Process)?;
    let raw = i32::try_from(id)?;
    let group = nix::unistd::Pid::from_raw(raw);
    let stdout = child.stdout.take().ok_or(Error::Process)?;
    let stderr = child.stderr.take().ok_or(Error::Process)?;
    let result = {
        let completion = async {
            let (stdout, stderr, status) =
                tokio::try_join!(capture(stdout), capture(stderr), async {
                    Ok::<_, Error>(child.wait().await?)
                })?;
            let message =
                serde_json::json!({"status":status.code(),"stdout":stdout,"stderr":stderr})
                    .to_string();
            Ok::<_, Error>(message)
        };
        tokio::select! {
            result = completion => result,
            _result = cancelled => Err(Error::Cancelled),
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

async fn shell(arguments: &Shell) -> Result<String, Error> {
    let mut command = shell_command(&arguments.command);
    let child = command.spawn()?;
    let (cancel, cancelled) = oneshot::channel();
    let worker = supervise(child, cancelled);
    let task = tokio::spawn(worker);
    let result = task.await?;
    drop(cancel);
    result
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
        "shell" => {
            let arguments = serde_json::from_str(arguments)?;
            shell(&arguments).await
        }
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

pub fn background(
    registry: &crate::jobs::Registry,
    id: u64,
    script: &str,
    stopped: oneshot::Receiver<()>,
) -> Result<(), Error> {
    let mut child = shell_command(script).spawn()?;
    let pid = child.id().ok_or(Error::Process)?;
    let raw = i32::try_from(pid)?;
    let group = nix::unistd::Pid::from_raw(raw);
    let stdout = child.stdout.take().ok_or(Error::Process)?;
    let stderr = child.stderr.take().ok_or(Error::Process)?;
    let registry = std::sync::Arc::clone(registry);
    let worker = tokio::spawn(async move {
        let outcome = {
            let completion = async {
                tokio::try_join!(
                    drain_tail(stdout, &registry, id),
                    drain_tail(stderr, &registry, id),
                    child.wait()
                )
            };
            tokio::select! {
                result = completion => match result {
                    Ok(((),(),status)) => status.to_string(),
                    Err(error) => format!("failed: {error}"),
                },
                _stop = stopped => "stopped".to_owned(),
            }
        };
        let signal = nix::sys::signal::Signal::SIGKILL;
        let outcome = match nix::sys::signal::killpg(group, signal) {
            Ok(()) | Err(nix::errno::Errno::ESRCH) => outcome,
            Err(error) => format!("cleanup failed: {error}"),
        };
        let outcome = match child.wait().await {
            Ok(_) => outcome,
            Err(error) => format!("wait failed: {error}"),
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
