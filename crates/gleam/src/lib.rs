mod boundary;
mod check;
mod compiler;
mod lower;
mod run;
mod worker;
pub use worker::worker;
pub mod domain;
pub mod host;

use serde::{Deserialize, Serialize};
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdout, Command},
    time::timeout,
};

#[derive(Serialize, Deserialize)]
pub struct Module {
    pub name: String,
    pub source: String,
}

#[derive(Serialize, Deserialize)]
pub enum Call {
    Evaluate(Entry),
    Render(domain::Facts),
    Status(Box<domain::Status>),
    Update(domain::Event),
}

#[derive(Clone, Serialize, Deserialize)]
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
    #[error("Extension call cancelled")]
    Cancelled,
    #[error("Permission denied: {0}")]
    Denied(String),
    #[error("Effect failed: {0}")]
    Effect(String),
    #[error("Gleam worker task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
    #[error("Gleam worker message exceeds 16 MiB")]
    TooLarge,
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
    #[error("Encoding Gleam call: {0}")]
    Encode(#[from] rmp_serde::encode::Error),
    #[error("Decoding Gleam result: {0}")]
    Decode(#[from] rmp_serde::decode::Error),
}

struct Worker {
    child: Child,
    output: BufReader<ChildStdout>,
}

pub struct Program {
    executable: Executable,
    image: Vec<u8>,
    worker: Option<Worker>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Profile {
    pub prelude: Duration,
    pub parse: Duration,
    pub imports: Duration,
    pub check: Duration,
    pub lower: Duration,
    pub checked: Vec<String>,
}

type Launch = fn(&mut Command) -> std::io::Result<Child>;

#[derive(Clone)]
struct Executable {
    path: PathBuf,
    launch: Launch,
}

#[derive(PartialEq, Eq)]
struct Revision {
    device: u64,
    inode: u64,
    changed: i64,
    nanos: i64,
}

fn revision(path: &Path) -> std::io::Result<Revision> {
    let file = path.metadata()?;
    Ok(Revision {
        device: file.dev(),
        inode: file.ino(),
        changed: file.ctime(),
        nanos: file.ctime_nsec(),
    })
}

pub struct Session {
    executable: Executable,
    compiler: Option<(Revision, Worker)>,
}

pub fn session(worker: &Path, launch: Launch) -> Session {
    Session {
        executable: Executable {
            path: worker.to_owned(),
            launch,
        },
        compiler: None,
    }
}

enum Role {
    Compiler,
    Evaluator,
}

async fn start(executable: &Executable, role: Role) -> Result<Worker, Error> {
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

pub async fn compile(
    session: &mut Session,
    modules: Vec<Module>,
) -> Result<(Program, Profile), Error> {
    let limit = Duration::from_secs(5);
    let build = candidate(session, modules);
    timeout(limit, build).await?
}

async fn candidate(
    session: &mut Session,
    modules: Vec<Module>,
) -> Result<(Program, Profile), Error> {
    let (profile, image) = build_image(session, modules).await?;
    let executable = session.executable.clone();
    let ready = evaluator(&executable, &image).await?;
    let worker = Some(ready);
    let program = Program {
        executable,
        image,
        worker,
    };
    Ok((program, profile))
}

async fn evaluator(executable: &Executable, image: &[u8]) -> Result<Worker, Error> {
    let mut evaluator = start(executable, Role::Evaluator).await?;
    exchange::<()>(&mut evaluator, image)
        .await?
        .map_err(Error::Diagnostic)?;
    Ok(evaluator)
}

async fn build_image(
    session: &mut Session,
    modules: Vec<Module>,
) -> Result<(Profile, Vec<u8>), Error> {
    let path = session.executable.path.clone();
    let (version, request) = tokio::task::spawn_blocking(move || -> Result<_, Error> {
        let version = revision(&path)?;
        let size = modules
            .iter()
            .map(|module| module.name.len() + module.source.len())
            .sum::<usize>();
        let bytes = encode(&modules, size)?;
        Ok((version, bytes))
    })
    .await??;
    let mut compiler = match session.compiler.take() {
        Some((cached, worker)) if version == cached => worker,
        _ => start(&session.executable, Role::Compiler).await?,
    };
    let result = exchange(&mut compiler, &request).await?;
    let result = match result {
        Ok(profile) => Ok((profile, receive(&mut compiler).await?)),
        Err(error) => Err(error),
    };
    session.compiler = Some((version, compiler));
    result.map_err(Error::Diagnostic)
}

pub async fn evaluate(program: &mut Program, entry: &Entry) -> Result<(Output, Duration), Error> {
    let entry = entry.clone();
    let size = entry.module.len() + entry.function.len();
    let call = Call::Evaluate(entry);
    invoke(program, &call, size).await
}

async fn invoke<T: serde::de::DeserializeOwned>(
    program: &mut Program,
    call: &Call,
    size: usize,
) -> Result<T, Error> {
    if size as u64 > MAX_FRAME {
        return Err(Error::TooLarge);
    }
    let request = rmp_serde::to_vec(call)?;
    if request.len() as u64 > MAX_FRAME {
        return Err(Error::TooLarge);
    }
    let mut worker = match program.worker.take() {
        Some(worker) => worker,
        None => {
            let restart = evaluator(&program.executable, &program.image);
            let limit = Duration::from_secs(5);
            timeout(limit, restart).await??
        }
    };
    let call = async {
        let input = worker.child.stdin.as_mut().ok_or(Error::Stopped)?;
        input.write_all(&request).await?;
        let size = worker.output.read_u32().await?;
        if u64::from(size) > MAX_FRAME {
            return Err(Error::TooLarge);
        }
        let mut bytes = vec![0; size as usize];
        worker.output.read_exact(&mut bytes).await?;
        let result: Result<T, String> = rmp_serde::from_slice(&bytes)?;
        Ok(result)
    };
    let limit = Duration::from_secs(1);
    let result = timeout(limit, call).await??;
    program.worker = Some(worker);
    result.map_err(Error::Diagnostic)
}

const MAX_FRAME: u64 = 16 * 1024 * 1024;

fn encode(request: &impl Serialize, size: usize) -> Result<Vec<u8>, Error> {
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

async fn exchange<T: serde::de::DeserializeOwned>(
    worker: &mut Worker,
    bytes: &[u8],
) -> Result<Result<T, String>, Error> {
    let input = worker.child.stdin.as_mut().ok_or(Error::Stopped)?;
    input.write_all(bytes).await?;
    let line = receive(worker).await?;
    serde_json::from_slice(&line).map_err(Error::Message)
}

async fn receive(worker: &mut Worker) -> Result<Vec<u8>, Error> {
    let mut line = Vec::new();
    let mut reader = (&mut worker.output).take(MAX_FRAME);
    reader.read_until(b'\n', &mut line).await?;
    if line.ends_with(b"\n") {
        return Ok(line);
    }
    if reader.limit() == 0 {
        return Err(Error::TooLarge);
    }
    let output = worker.child.stderr.take().ok_or(Error::Stopped)?;
    let mut stderr = String::new();
    let mut reader = BufReader::new(output).take(4096);
    reader.read_line(&mut stderr).await?;
    let status = worker.child.wait().await?;
    let error = Error::Exit(status, stderr);
    Err(error)
}
