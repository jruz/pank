use crate::{
    primitives::Error,
    protocol::{Call, ImageId, Message},
};
use serde::Serialize;
use std::{path::PathBuf, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdout, Command},
};

pub(crate) struct Worker {
    child: Child,
    output: BufReader<ChildStdout>,
}

pub(crate) type Launch = fn(&mut Command) -> std::io::Result<Child>;

#[derive(Clone)]
pub(crate) struct Executable {
    pub(crate) path: PathBuf,
    pub(crate) launch: Launch,
}

pub(crate) enum Role {
    Compiler,
    Evaluator,
}

pub(super) async fn start(executable: &Executable, role: Role) -> Result<Worker, Error> {
    let executable = executable.clone();
    tokio::task::spawn_blocking(move || launch(executable, role)).await?
}

fn launch(executable: Executable, role: Role) -> Result<Worker, Error> {
    let (stdin, stdout, stderr) = (Stdio::piped(), Stdio::piped(), Stdio::piped());
    let mut command = Command::new(executable.path);
    if matches!(role, Role::Compiler) {
        command.arg("compile");
    }
    command
        .env_clear()
        .stdin(stdin)
        .stdout(stdout)
        .stderr(stderr)
        .kill_on_drop(true);
    let mut child = (executable.launch)(&mut command)?;
    let stdout = child.stdout.take().ok_or(Error::Stopped)?;
    let output = BufReader::new(stdout);
    Ok(Worker { child, output })
}

pub(super) async fn send(worker: &mut Worker, message: Message) -> Result<(), Error> {
    let bytes = rmp_serde::to_vec(&message)?;
    let input = worker.child.stdin.as_mut().ok_or(Error::Stopped)?;
    input.write_all(&bytes).await?;
    Ok(())
}

pub(super) async fn invoke<T: serde::de::DeserializeOwned>(
    worker: &mut Worker,
    request: &[u8],
) -> Result<Result<T, String>, Error> {
    let result = frame(worker, request).await;
    if matches!(&result, Err(Error::Io(error)) if matches!(error.kind(), std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::BrokenPipe))
    {
        return exited(worker).await;
    }
    result
}

async fn frame<T: serde::de::DeserializeOwned>(
    worker: &mut Worker,
    request: &[u8],
) -> Result<Result<T, String>, Error> {
    let input = worker.child.stdin.as_mut().ok_or(Error::Stopped)?;
    input.write_all(request).await?;
    let size = worker.output.read_u32().await?;
    if u64::from(size) > MAX_FRAME {
        return Err(Error::TooLarge);
    }
    let mut bytes = vec![0; size as usize];
    worker.output.read_exact(&mut bytes).await?;
    let result: Result<T, String> = rmp_serde::from_slice(&bytes)?;
    Ok(result)
}

const MAX_FRAME: u64 = 16 * 1024 * 1024;

pub(super) fn encode_call(id: ImageId, call: Call, size: usize) -> Result<Vec<u8>, Error> {
    if size as u64 > MAX_FRAME {
        return Err(Error::TooLarge);
    }
    let message = Message::Invoke(id, call);
    let request = rmp_serde::to_vec(&message)?;
    if request.len() as u64 > MAX_FRAME {
        return Err(Error::TooLarge);
    }
    Ok(request)
}

pub(super) fn encode(request: &impl Serialize, size: usize) -> Result<Vec<u8>, Error> {
    if size as u64 > MAX_FRAME {
        return Err(Error::TooLarge);
    }
    let mut bytes = serde_json::to_vec(request)?;
    bytes.push(b'\n');
    if bytes.len() as u64 > MAX_FRAME {
        return Err(Error::TooLarge);
    }
    Ok(bytes)
}

pub(super) async fn exchange<T: serde::de::DeserializeOwned>(
    worker: &mut Worker,
    bytes: &[u8],
) -> Result<Result<T, String>, Error> {
    let input = worker.child.stdin.as_mut().ok_or(Error::Stopped)?;
    input.write_all(bytes).await?;
    let line = receive(worker).await?;
    serde_json::from_slice(&line).map_err(Error::Message)
}

pub(super) async fn receive(worker: &mut Worker) -> Result<Vec<u8>, Error> {
    let mut line = Vec::new();
    let mut reader = (&mut worker.output).take(MAX_FRAME);
    reader.read_until(b'\n', &mut line).await?;
    if line.ends_with(b"\n") {
        return Ok(line);
    }
    if reader.limit() == 0 {
        return Err(Error::TooLarge);
    }
    exited(worker).await
}

async fn exited<T>(worker: &mut Worker) -> Result<T, Error> {
    let output = worker.child.stderr.take().ok_or(Error::Stopped)?;
    let mut stderr = String::new();
    let mut reader = BufReader::new(output).take(4096);
    reader.read_line(&mut stderr).await?;
    let status = worker.child.wait().await?;
    let error = Error::Exit(status, stderr);
    Err(error)
}
