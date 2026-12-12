use std::io::{Read as _, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::{fs, io, os::unix::fs::MetadataExt as _, path, process};
use tokio::{io::AsyncReadExt as _, sync::oneshot};

const OUTPUT_LIMIT: u64 = 0x0001_0000;
const WRITE_LIMIT: usize = 0x0010_0000;
const SHELL_SECONDS: u64 = 10;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Arguments(#[from] serde_json::Error),
    #[error("Shell cancelled")]
    Cancelled,
    #[error(transparent)]
    Configuration(#[from] std::env::VarError),
    #[error(transparent)]
    Integer(#[from] std::num::TryFromIntError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("Tool output exceeds 65536 bytes")]
    OutputLimit,
    #[error("Path must be relative to the project without traversal or symlinks")]
    Path,
    #[error("Project overlaps private Pank state")]
    PrivateState,
    #[error("Shell did not provide a process ID or output pipe")]
    Process,
    #[error(transparent)]
    Signal(#[from] nix::errno::Errno),
    #[error(transparent)]
    Task(#[from] tokio::task::JoinError),
    #[error("Shell exceeded 10 seconds")]
    Timeout,
    #[error("Unknown tool: {0}")]
    Unknown(String),
    #[error("Write exceeds 1048576 bytes")]
    WriteLimit,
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
        {"type":"function","name":"shell","description":"Run a shell command in the project. Maximum 10 seconds and 65536 output bytes per stream.","strict":true,"parameters":{"type":"object","properties":{"command":{"type":"string"}},"required":["command"],"additionalProperties":false}},
        {"type":"function","name":"read","description":"Read a project-relative regular file, up to 65536 bytes. Traversal and symlinks are forbidden.","strict":true,"parameters":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"],"additionalProperties":false}},
        {"type":"function","name":"write","description":"Write a project-relative regular file, up to 1048576 bytes. Parent directories must exist. Traversal and symlinks are forbidden.","strict":true,"parameters":{"type":"object","properties":{"path":{"type":"string"},"content":{"type":"string"}},"required":["path","content"],"additionalProperties":false}}
    ])
}

async fn project() -> Result<path::PathBuf, Error> {
    let root = tokio::fs::canonicalize(".").await?;
    let credentials = crate::config::credentials()?;
    let private_path = credentials.parent().ok_or(Error::Path)?;
    let private = if tokio::fs::try_exists(private_path).await? {
        tokio::fs::canonicalize(private_path).await?
    } else {
        private_path.to_path_buf()
    };
    if private.starts_with(&root) || root.starts_with(&private) {
        return Err(Error::PrivateState);
    }
    Ok(root)
}

fn components(value: &str) -> Result<Vec<&std::ffi::OsStr>, Error> {
    if value.is_empty() || value.split('/').any(|part| part == "." || part == "..") {
        return Err(Error::Path);
    }
    path::Path::new(value)
        .components()
        .map(|component| match component {
            path::Component::Normal(name) => Ok(name),
            path::Component::Prefix(_)
            | path::Component::RootDir
            | path::Component::CurDir
            | path::Component::ParentDir => Err(Error::Path),
        })
        .collect()
}

fn descriptor_path(directory: &fs::File, name: &std::ffi::OsStr) -> path::PathBuf {
    use std::os::fd::AsRawFd as _;
    path::PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd())).join(name)
}

fn open_file(root: &path::Path, value: &str, write: bool) -> Result<fs::File, Error> {
    let names = components(value)?;
    let (name, parents) = names.split_last().ok_or(Error::Path)?;
    let mut directory = fs::File::open(root)?;
    for parent in parents {
        let next = descriptor_path(&directory, parent);
        directory = fs::OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_DIRECTORY)
            .open(next)?;
    }
    let target = descriptor_path(&directory, name);
    let file = fs::OpenOptions::new()
        .read(!write)
        .write(write)
        .create(write)
        .mode(0o600)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(target)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(Error::Path);
    }
    Ok(file)
}

fn read_file(root: &path::Path, value: &str) -> Result<String, Error> {
    let file = open_file(root, value, false)?;
    let mut bytes = Vec::new();
    file.take(OUTPUT_LIMIT + 1).read_to_end(&mut bytes)?;
    bounded_text(&bytes)
}

fn write_file(root: &path::Path, arguments: &Write) -> Result<String, Error> {
    if arguments.content.len() > WRITE_LIMIT {
        return Err(Error::WriteLimit);
    }
    let mut file = open_file(root, &arguments.path, true)?;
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

async fn shell_command(root: &path::Path, script: &str) -> Result<tokio::process::Command, Error> {
    let mut command = tokio::process::Command::new("setpriv");
    command.args(["--no-new-privs", "--landlock-access", "fs"]);
    command.arg("--landlock-rule").arg(format!("path-beneath:execute,write-file,read-file,read-dir,remove-dir,remove-file,make-dir,make-reg,make-sock,make-fifo,make-sym,refer,truncate:{}", root.display()));
    for directory in ["/usr", "/bin", "/lib", "/lib64", "/nix/store"] {
        if tokio::fs::try_exists(directory).await? {
            command.arg("--landlock-rule").arg(format!(
                "path-beneath:execute,read-file,read-dir:{directory}"
            ));
        }
    }
    command.args([
        "--landlock-rule",
        "path-beneath:read-file,write-file:/dev/null",
        "--",
        "/bin/sh",
        "-c",
        script,
    ]);
    let stdin = process::Stdio::null();
    let stdout = process::Stdio::piped();
    let stderr = process::Stdio::piped();
    command
        .current_dir(root)
        .env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("HOME", root)
        .env("TMPDIR", root)
        .stdin(stdin)
        .stdout(stdout)
        .stderr(stderr)
        .process_group(0)
        .kill_on_drop(true);
    Ok(command)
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
            () = tokio::time::sleep(std::time::Duration::from_secs(SHELL_SECONDS)) => Err(Error::Timeout),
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

async fn shell(root: &path::Path, arguments: &Shell) -> Result<String, Error> {
    let mut command = shell_command(root, &arguments.command).await?;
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
        "shell" => {
            let arguments = serde_json::from_str(arguments)?;
            let root = project().await?;
            shell(&root, &arguments).await
        }
        "read" => {
            let arguments: Read = serde_json::from_str(arguments)?;
            let root = project().await?;
            tokio::task::spawn_blocking(move || read_file(&root, &arguments.path)).await?
        }
        "write" => {
            let arguments = serde_json::from_str(arguments)?;
            let root = project().await?;
            tokio::task::spawn_blocking(move || write_file(&root, &arguments)).await?
        }
        _ => {
            let value = name.to_owned();
            let failure = Error::Unknown(value);
            Err(failure)
        }
    }
}
