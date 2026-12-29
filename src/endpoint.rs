use crate::{
    identity,
    peers::{self, Agent, Message, Request, Response, Status},
};
use std::{io, os::unix::fs::DirBuilderExt as _, path, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    net::{UnixListener, UnixStream},
    sync::{mpsc, watch},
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
    route: watch::Receiver<Route>,
}

#[derive(Clone)]
struct Route {
    agent: Agent,
    inbox: mpsc::Sender<serde_json::Value>,
}
pub struct Endpoint {
    inode: Option<u64>,
    route: watch::Sender<Route>,
    server: task::AbortHandle,
    socket: path::PathBuf,
}

pub type Lease = scopeguard::ScopeGuard<Endpoint, fn(Endpoint)>;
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
    let route = owner.route.borrow();
    let agent = &route.agent;
    if let Err(error) = owner.route.has_changed() {
        tracing::debug!(%error);
        return Err("Session closed");
    }
    if agent.instance_id != *instance {
        return Err("The session restarted");
    }
    if agent.id != *peers::recipient(message) {
        return Err("The message is for another session");
    }
    let data = serde_json::to_value(message).map_err(|error| {
        tracing::error!(%error);
        "Cannot read the message"
    })?;
    route.inbox.try_send(data).map_err(|error| {
        tracing::warn!(%error);
        "Mailbox unavailable"
    })
}

fn respond(owner: &Owner, frame: &str) -> Response {
    let refused = |message: String| Response::Error { message };
    match serde_json::from_str(frame) {
        Ok(Request::Me) => Response::Identity {
            agent: owner.route.borrow().agent.clone(),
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

pub fn identity(session: String, status: Status) -> Result<Agent, Error> {
    let id = peers::id(session)?;
    let instance = identity::create()?;
    let instance_id = peers::id(instance)?;
    let project = std::env::current_dir().map_err(peers::Error::Io)?;
    Ok(Agent {
        id,
        instance_id,
        project_path: project.display().to_string(),
        status,
    })
}
pub async fn listen(
    agent: Agent,
    inbox: mpsc::Sender<serde_json::Value>,
    directory: String,
) -> Result<Endpoint, Error> {
    let claimed = agent.id.clone();
    let socket = task::spawn_blocking(move || claim(&directory, &claimed)).await??;
    let failed = |error| {
        let file = socket.clone();
        Error::Listen(file, error)
    };

    let listener =
        peers::with_socket_path(&socket, |file| UnixListener::bind(file)).map_err(failed)?;

    let target = Route { agent, inbox };
    let (route, receiver) = watch::channel(target);
    let owner = Arc::new(Owner { route: receiver });
    let service = serve(listener, owner);
    let server = tokio::spawn(service).abort_handle();
    let inode = peers::inode(&socket)?;
    Ok(Endpoint {
        inode,
        route,
        server,
        socket,
    })
}

pub fn report(endpoint: &Endpoint, status: Status) {
    endpoint
        .route
        .send_modify(|target| target.agent.status = status);
}

pub fn transfer(endpoint: &Endpoint, inbox: mpsc::Sender<serde_json::Value>, agent: Agent) {
    let target = Route { agent, inbox };
    endpoint.route.send_replace(target);
}
pub fn lease(endpoint: Endpoint) -> Lease {
    scopeguard::guard(endpoint, close)
}
fn close(endpoint: Endpoint) {
    let Endpoint {
        inode,
        server,
        socket,
        ..
    } = endpoint;
    server.abort();
    if let Some(owned) = inode
        && let Err(error) = peers::remove(&socket, owned)
    {
        tracing::error!(%error);
    }
}
