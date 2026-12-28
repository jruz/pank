use serde::{Deserialize, Serialize};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdout, Command},
    time::timeout,
};

#[derive(Serialize, Deserialize)]
pub struct Module {
    pub name: String,
    pub source: String,
}

#[derive(Serialize, Deserialize)]
pub struct Entry {
    pub module: String,
    pub function: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Output {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Diagnostic(String),
    #[error("Gleam worker exited with {0}: {1}")]
    Exit(std::process::ExitStatus, String),
    #[error("Gleam worker stopped")]
    Stopped,
    #[error("Gleam worker timed out")]
    Timeout(#[from] tokio::time::error::Elapsed),
    #[error("Gleam worker I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid Gleam worker message: {0}")]
    Message(#[from] serde_json::Error),
}

struct Worker {
    child: Child,
    output: BufReader<ChildStdout>,
}

pub struct Program(Option<Worker>);

pub async fn compile(
    worker: &Path,
    launch: fn(&mut Command) -> std::io::Result<Child>,
    modules: &[Module],
) -> Result<Program, Error> {
    let (stdin, stdout, stderr) = (Stdio::piped(), Stdio::piped(), Stdio::piped());
    let mut command = Command::new(worker);
    command
        .env_clear()
        .stdin(stdin)
        .stdout(stdout)
        .stderr(stderr)
        .kill_on_drop(true);
    let mut child = launch(&mut command)?;
    let stdout = child.stdout.take().ok_or(Error::Stopped)?;
    let output = BufReader::new(stdout);
    let mut worker = Worker { child, output };
    let deadline = Duration::from_secs(5);
    let load = exchange::<()>(&mut worker, modules);
    timeout(deadline, load).await??.map_err(Error::Diagnostic)?;
    let worker = Some(worker);
    let program = Program(worker);
    Ok(program)
}

pub async fn evaluate(program: &mut Program, entry: &Entry) -> Result<Output, Error> {
    let mut worker = program.0.take().ok_or(Error::Stopped)?;
    let deadline = Duration::from_secs(1);
    let call = exchange(&mut worker, entry);
    let result = timeout(deadline, call).await??;
    program.0 = Some(worker);
    result.map_err(Error::Diagnostic)
}

async fn exchange<T: serde::de::DeserializeOwned>(
    worker: &mut Worker,
    request: &(impl Serialize + ?Sized),
) -> Result<Result<T, String>, Error> {
    let mut bytes = serde_json::to_vec(request)?;
    bytes.push(b'\n');
    worker
        .child
        .stdin
        .as_mut()
        .ok_or(Error::Stopped)?
        .write_all(&bytes)
        .await?;
    let mut line = String::new();
    if worker.output.read_line(&mut line).await? == 0 {
        let output = worker.child.stderr.take().ok_or(Error::Stopped)?;
        let mut stderr = String::new();
        let mut reader = BufReader::new(output);
        reader.read_line(&mut stderr).await?;
        let status = worker.child.wait().await?;
        let failure = Error::Exit(status, stderr);
        return Err(failure);
    }
    let result = serde_json::from_str(&line)?;
    Ok(result)
}
