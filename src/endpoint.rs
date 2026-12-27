use crate::{
    events::{self, Emitter, Event},
    identity,
    peers::{self, Agent, Message, Request, Response, Status},
};
use std::{io, os::unix::fs::DirBuilderExt as _, path, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    net::{UnixListener, UnixStream},
    sync::watch,
    task, time,
};

const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Cannot listen on {0}: {1}")]
    Listen(path::PathBuf, io::Error),
    #[error("This session is already online in another process")]
    Owned,
    #[error(transparent)]
    Peers(#[from] peers::Error),
    #[error(transparent)]
    Random(#[from] getrandom::Error),
    #[error(transparent)]
    Task(#[from] task::JoinError),
}

struct Owner {
    agent: watch::Receiver<Agent>,
    emitter: Emitter,
}

pub struct Endpoint {
    agent: watch::Sender<Agent>,
    inode: Option<u64>,
    server: task::AbortHandle,
    socket: path::PathBuf,
}

fn claim(name: &str, id: &peers::Id) -> Result<path::PathBuf, Error> {
    let directory = peers::directory(name)?;
    let created = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&directory);
    let socket = peers::socket(&directory, id);
    if let Err(error) = created {
        let failure = Error::Listen(socket, error);
        return Err(failure);
    }
    if peers::find(&directory, id)?.is_some() {
        return Err(Error::Owned);
    }
    Ok(socket)
}

fn receive(owner: &Owner, instance: &peers::Id, message: &Message) -> Result<(), &'static str> {
    let agent = owner.agent.borrow().clone();
    if agent.instance_id != *instance {
        return Err("The session restarted");
    }
    if agent.id != *peers::recipient(message) {
        return Err("The message is for another session");
    }
    let event = match serde_json::to_value(message) {
        Ok(content) => Event::PeerMessage { message: content },
        Err(error) => {
            tracing::error!(%error);
            return Err("Cannot read the message");
        }
    };
    events::emit(&owner.emitter, &event);
    Ok(())
}

fn respond(owner: &Owner, frame: &str) -> Response {
    let refused = |message: String| Response::Error { message };
    match serde_json::from_str(frame) {
        Ok(Request::Me) => Response::Identity {
            agent: owner.agent.borrow().clone(),
        },
        Ok(Request::Receive {
            instance_id,
            message,
        }) => match receive(owner, &instance_id, &message) {
            Ok(()) => Response::Accepted,
            Err(reason) => {
                let text = reason.to_owned();
                refused(text)
            }
        },
        Err(error) => {
            let text = error.to_string();
            refused(text)
        }
    }
}

async fn answer(owner: Arc<Owner>, mut stream: UnixStream) -> io::Result<()> {
    let mut frame = String::new();
    let (input, mut output) = stream.split();
    let limited = input.take(peers::FRAME_LIMIT);
    let mut reader = BufReader::new(limited);
    reader.read_line(&mut frame).await?;
    let response = respond(&owner, &frame);
    let mut bytes = serde_json::to_vec(&response)?;
    bytes.push(b'\n');
    output.write_all(&bytes).await
}

async fn converse(owner: Arc<Owner>, stream: UnixStream) {
    let exchange = answer(owner, stream);
    match time::timeout(TIMEOUT, exchange).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => tracing::warn!(%error),
        Err(error) => tracing::warn!(%error),
    }
}

async fn serve(listener: UnixListener, owner: Arc<Owner>) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let shared = Arc::clone(&owner);
                let conversation = converse(shared, stream);
                tokio::spawn(conversation);
            }
            Err(error) => {
                tracing::error!(%error);
                return;
            }
        }
    }
}

pub async fn listen(
    emitter: &Emitter,
    directory: String,
    status: Status,
) -> Result<Endpoint, Error> {
    let session = events::session(emitter).to_owned();
    let id = peers::id(session)?;
    let instance = identity::create()?;
    let instance_id = peers::id(instance)?;
    let claimed = id.clone();
    let socket = task::spawn_blocking(move || claim(&directory, &claimed)).await??;
    let failed = |error| {
        let file = socket.clone();
        Error::Listen(file, error)
    };
    let project = std::env::current_dir().map_err(failed)?;
    let listener =
        peers::with_socket_path(&socket, |file| UnixListener::bind(file)).map_err(failed)?;
    let (agent, identity) = watch::channel(Agent {
        id,
        instance_id,
        project_path: project.display().to_string(),
        status,
    });
    let owner = Arc::new(Owner {
        agent: identity,
        emitter: emitter.clone(),
    });
    let service = serve(listener, owner);
    let server = tokio::spawn(service).abort_handle();
    let inode = peers::inode(&socket)?;
    Ok(Endpoint {
        agent,
        inode,
        server,
        socket,
    })
}

pub fn report(endpoint: &Endpoint, status: Status) {
    endpoint.agent.send_modify(|agent| agent.status = status);
}

pub fn close(endpoint: Endpoint) -> Result<(), Error> {
    let Endpoint {
        inode,
        server,
        socket,
        ..
    } = endpoint;
    server.abort();
    if let Some(owned) = inode {
        peers::remove(&socket, owned)?;
    }
    Ok(())
}
