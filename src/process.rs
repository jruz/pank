use crate::shell;
use std::{io, process, time};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader, Lines},
    process::{Child, ChildStderr, ChildStdin, ChildStdout},
    sync::{mpsc, watch},
    task,
};

const GRACE: time::Duration = time::Duration::from_secs(2);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0} exited: {1}")]
    Exited(String, String),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("{0}")]
    Missing(String),
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize)]
pub struct Launch {
    pub arguments: Vec<String>,
    pub command: String,
    pub environment: Vec<(String, String)>,
    pub hidden: Vec<String>,
    pub identity: String,
    pub input: Vec<String>,
    pub interrupt: String,
    pub missing: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Idle,
    Running,
    Submitted,
}

pub type Guard = watch::Sender<Phase>;

#[derive(Debug)]
enum Command {
    Interrupt(String),
    Send(String),
    Watch(watch::Receiver<Phase>),
}

#[derive(Debug)]
pub struct Process {
    command: String,
    commands: mpsc::UnboundedSender<Command>,
    lines: mpsc::UnboundedReceiver<String>,
    task: task::JoinHandle<io::Result<String>>,
}

struct Pipes {
    errors: task::JoinHandle<io::Result<String>>,
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
}

pub async fn last_line(stderr: ChildStderr) -> io::Result<String> {
    let mut lines = BufReader::new(stderr).lines();
    let mut last = String::new();
    while let Some(line) = lines.next_line().await? {
        if !line.trim().is_empty() {
            last = line;
        }
    }
    Ok(last)
}

fn pipes(child: &mut Child) -> io::Result<Pipes> {
    let closed = || io::Error::other("process pipe unavailable");
    let input = child.stdin.take().ok_or_else(closed)?;
    let stdout = child.stdout.take().ok_or_else(closed)?;
    let stderr = child.stderr.take().ok_or_else(closed)?;
    let reading = last_line(stderr);
    let opened = Pipes {
        errors: tokio::spawn(reading),
        input,
        output: BufReader::new(stdout).lines(),
    };
    Ok(opened)
}

async fn abandoned(phase: Option<&mut watch::Receiver<Phase>>) -> Phase {
    let Some(receiver) = phase else {
        return std::future::pending().await;
    };
    if let Err(error) = receiver.wait_for(|_| false).await {
        tracing::trace!(%error);
    }
    *receiver.borrow()
}

async fn send(input: &mut ChildStdin, line: &str) -> io::Result<()> {
    let text = format!("{line}\n");
    let bytes = text.as_bytes();
    input.write_all(bytes).await?;
    input.flush().await
}

async fn exchange(
    pipes: &mut Pipes,
    interrupt: &mut String,
    commands: &mut mpsc::UnboundedReceiver<Command>,
    lines: &mpsc::UnboundedSender<String>,
) -> io::Result<()> {
    let mut phase = None;
    loop {
        tokio::select! {
            command = commands.recv() => match command {
                None => return Ok(()),
                Some(Command::Interrupt(line)) => *interrupt = line,
                Some(Command::Send(line)) => send(&mut pipes.input, &line).await?,
                Some(Command::Watch(receiver)) => phase = Some(receiver),
            },
            line = pipes.output.next_line() => {
                let Some(text) = line? else {
                    return Ok(());
                };
                if lines.send(text).is_err() {
                    return Ok(());
                }
            }
            last = abandoned(phase.as_mut()) => {
                phase = None;
                match last {
                    Phase::Idle => {}
                    Phase::Running => {
                        if !interrupt.is_empty() {
                            send(&mut pipes.input, interrupt).await?;
                        }
                    }
                    Phase::Submitted => return Ok(()),
                }
            }
        }
    }
}

async fn supervise(
    mut child: Child,
    mut pipes: Pipes,
    mut interrupt: String,
    mut commands: mpsc::UnboundedReceiver<Command>,
    lines: mpsc::UnboundedSender<String>,
) -> io::Result<String> {
    let exchanged = exchange(&mut pipes, &mut interrupt, &mut commands, &lines).await;
    let Pipes { errors, input, .. } = pipes;
    drop(input);
    let finish = async {
        let status = child.wait().await?;
        let reported = errors.await.map_err(io::Error::other)??;
        let ended = (status, reported);
        Ok::<_, io::Error>(ended)
    };
    let Ok(finished) = time_limit(finish).await else {
        child.kill().await?;
        let reason = "did not stop in time".to_owned();
        return Ok(reason);
    };
    let (status, reported) = finished?;
    if !reported.is_empty() {
        return Ok(reported);
    }
    exchanged?;
    let reason = status.to_string();
    Ok(reason)
}

async fn time_limit<T>(task: impl Future<Output = T>) -> Result<T, tokio::time::error::Elapsed> {
    tokio::time::timeout(GRACE, task).await
}

fn spawn(launch: &Launch, extra: &[String]) -> io::Result<Child> {
    let mut command = tokio::process::Command::new(&launch.command);
    let stdin = process::Stdio::piped();
    let stdout = process::Stdio::piped();
    let stderr = process::Stdio::piped();
    for name in &launch.hidden {
        command.env_remove(name);
    }
    let variables = launch.environment.iter().map(|(name, value)| (name, value));
    command
        .args(&launch.arguments)
        .args(extra)
        .envs(variables)
        .stdin(stdin)
        .stdout(stdout)
        .stderr(stderr)
        .process_group(0)
        .kill_on_drop(true);
    shell::spawn(&mut command)
}

pub fn start(launch: &Launch, extra: &[String]) -> Result<Process, Error> {
    let mut child = spawn(launch, extra).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            let message = launch.missing.clone();
            return Error::Missing(message);
        }
        Error::Io(error)
    })?;
    let pipes = pipes(&mut child)?;
    let (commands, receiver) = mpsc::unbounded_channel();
    let (sender, lines) = mpsc::unbounded_channel();
    let interrupt = launch.interrupt.clone();
    let supervision = supervise(child, pipes, interrupt, receiver, sender);
    let started = Process {
        command: launch.command.clone(),
        commands,
        lines,
        task: tokio::spawn(supervision),
    };
    write(&started, &launch.input);
    Ok(started)
}

fn command(process: &Process, command: Command) {
    if let Err(error) = process.commands.send(command) {
        tracing::debug!(%error);
    }
}

pub fn write(process: &Process, lines: &[String]) {
    for line in lines {
        let text = line.clone();
        let message = Command::Send(text);
        command(process, message);
    }
}

pub fn set_interrupt(process: &Process, line: String) {
    let message = Command::Interrupt(line);
    command(process, message);
}

#[must_use]
pub fn guard(process: &Process) -> Guard {
    let (sender, receiver) = watch::channel(Phase::Submitted);
    let observation = Command::Watch(receiver);
    command(process, observation);
    sender
}

#[must_use]
pub fn alive(process: &Process) -> bool {
    !process.commands.is_closed()
}

pub async fn read(process: &mut Process) -> Result<String, Error> {
    if let Some(line) = process.lines.recv().await {
        return Ok(line);
    }
    let reason = (&mut process.task).await.map_err(io::Error::other)??;
    let command = process.command.clone();
    let failure = Error::Exited(command, reason);
    Err(failure)
}

pub async fn close(process: Process) -> Result<(), Error> {
    let Process {
        commands,
        lines,
        task,
        ..
    } = process;
    drop(commands);
    drop(lines);
    let reason = task.await.map_err(io::Error::other)??;
    tracing::debug!(reason);
    Ok(())
}
