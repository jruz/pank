use crate::{config, identity};
use serde::{Deserialize, Deserializer, Serialize};
use std::{
    env, fs,
    io::{self, BufRead as _, Read as _, Write as _},
    os::unix::{
        fs::{self as unix, DirBuilderExt as _, MetadataExt as _},
        net::{SocketAddr, UnixStream},
    },
    path, time,
};

pub const FRAME_LIMIT: u64 = 0x0002_0000;
const TEXT_LIMIT: usize = 8000;
const TIMEOUT: time::Duration = time::Duration::from_millis(300);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("The session closed the connection without answering")]
    Closed,
    #[error(transparent)]
    Config(#[from] env::VarError),
    #[error("Expected a full session or message ID")]
    Id,
    #[error("Another session answered for {0}")]
    Identity(String),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("Session {0} is offline")]
    Offline(String),
    #[error("Cannot create a message ID: {0}")]
    Random(#[from] getrandom::Error),
    #[error("Cannot send a message to this same session")]
    Recipient,
    #[error("The session refused the request: {0}")]
    Rejected(String),
    #[error("The session did not answer in time")]
    Timeout,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Id(String);

#[derive(Debug, Serialize)]
struct Text(String);

#[derive(Clone, Copy, Debug, Deserialize, Serialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Busy,
    Idle,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Priority {
    Normal,
    Urgent,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Draft {
    #[serde(deserialize_with = "read_text")]
    message: Text,
    priority: Priority,
    #[serde(deserialize_with = "read_id")]
    recipient_id: Id,
    #[serde(
        default,
        deserialize_with = "read_reply",
        skip_serializing_if = "Option::is_none"
    )]
    reply_to: Option<Id>,
    #[serde(deserialize_with = "read_id")]
    sender_id: Id,
    sender_project_path: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    #[serde(flatten)]
    draft: Draft,
    #[serde(deserialize_with = "read_id")]
    id: Id,
    sent_at: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Queued {
    #[serde(flatten)]
    message: Message,
    recipient_project_path: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
    #[serde(deserialize_with = "read_id")]
    pub id: Id,
    #[serde(deserialize_with = "read_id")]
    pub instance_id: Id,
    pub project_path: String,
    pub status: Status,
}

#[derive(Deserialize, Serialize)]
#[serde(
    tag = "action",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum Request {
    Me,
    Receive {
        #[serde(deserialize_with = "read_id")]
        instance_id: Id,
        message: Box<Message>,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Response {
    Accepted,
    Error { message: String },
    Identity { agent: Agent },
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum Peer {
    Online(Agent),
    Unreachable { error: String, id: Id },
}

#[must_use]
pub fn into_text(id: Id) -> String {
    id.0
}

pub fn id(text: String) -> Result<Id, Error> {
    let length = text.len();
    let valid = (1..=64).contains(&length)
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
    if !valid {
        return Err(Error::Id);
    }
    let id = Id(text);
    Ok(id)
}

fn read_id<'de, D>(source: D) -> Result<Id, D::Error>
where
    D: Deserializer<'de>,
{
    let text = String::deserialize(source)?;
    id(text).map_err(serde::de::Error::custom)
}

fn read_reply<'de, D>(source: D) -> Result<Option<Id>, D::Error>
where
    D: Deserializer<'de>,
{
    let reply = Option::<String>::deserialize(source)?;
    reply.map(id).transpose().map_err(serde::de::Error::custom)
}

fn read_text<'de, D>(source: D) -> Result<Text, D::Error>
where
    D: Deserializer<'de>,
{
    let text = String::deserialize(source)?;
    let length = text.encode_utf16().count();
    if !(1..=TEXT_LIMIT).contains(&length) {
        let reason = format!("Expected a message of 1-{TEXT_LIMIT} characters");
        let error = serde::de::Error::custom(reason);
        return Err(error);
    }
    let message = Text(text);
    Ok(message)
}

#[must_use]
pub const fn recipient(message: &Message) -> &Id {
    &message.draft.recipient_id
}

pub fn directory(name: &str) -> Result<path::PathBuf, Error> {
    let path = config::directory()?.join(name);
    Ok(path)
}

#[must_use]
pub fn socket(directory: &path::Path, id: &Id) -> path::PathBuf {
    let name = format!("{}.sock", id.0);
    directory.join(name)
}

pub fn with_socket_path<T, F>(socket: &path::Path, operation: F) -> io::Result<T>
where
    F: FnOnce(&path::Path) -> io::Result<T>,
{
    match SocketAddr::from_pathname(socket) {
        Ok(_) => return operation(socket),
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => tracing::trace!(%error),
        Err(error) => return Err(error),
    }
    let parent = socket.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let target = path::absolute(parent)?;
    let name = socket.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let nonce = getrandom::u64().map_err(io::Error::other)?;
    let directory = format!("/tmp/pank-{nonce:016x}");
    fs::DirBuilder::new().mode(0o700).create(&directory)?;
    scopeguard::defer! {
        if let Err(error) = fs::remove_dir(&directory) {
            tracing::warn!(%error);
        }
    }
    let link = path::Path::new(&directory).join("s");
    unix::symlink(target, &link)?;
    scopeguard::defer! {
        if let Err(error) = fs::remove_file(&link) {
            tracing::warn!(%error);
        }
    }
    let short = link.join(name);
    operation(&short)
}

fn connect(socket: &path::Path) -> io::Result<UnixStream> {
    with_socket_path(socket, |file| UnixStream::connect(file))
}

pub fn inode(socket: &path::Path) -> Result<Option<u64>, Error> {
    match fs::metadata(socket) {
        Ok(metadata) => {
            let number = metadata.ino();
            let found = Some(number);
            Ok(found)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            tracing::trace!(%error);
            Ok(None)
        }
        Err(error) => {
            let failure = Error::Io(error);
            Err(failure)
        }
    }
}

pub fn remove(socket: &path::Path, owned: u64) -> Result<(), Error> {
    if inode(socket)? == Some(owned) {
        fs::remove_file(socket)?;
    }
    Ok(())
}

fn failure(error: io::Error) -> Error {
    if matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    ) {
        return Error::Timeout;
    }
    Error::Io(error)
}

fn exchange(mut stream: UnixStream, request: &Request) -> Result<Response, Error> {
    let limit = Some(TIMEOUT);
    stream.set_read_timeout(limit)?;
    stream.set_write_timeout(limit)?;
    let mut frame = serde_json::to_vec(request)?;
    frame.push(b'\n');
    stream.write_all(&frame).map_err(failure)?;
    let mut answer = String::new();
    io::BufReader::new(stream)
        .take(FRAME_LIMIT)
        .read_line(&mut answer)
        .map_err(failure)?;
    if answer.is_empty() {
        return Err(Error::Closed);
    }
    match serde_json::from_str(&answer)? {
        Response::Error { message } => {
            let refusal = Error::Rejected(message);
            Err(refusal)
        }
        response @ (Response::Accepted | Response::Identity { .. }) => Ok(response),
    }
}

pub fn find(directory: &path::Path, id: &Id) -> Result<Option<Agent>, Error> {
    let file = socket(directory, id);
    let Some(owned) = inode(&file)? else {
        return Ok(None);
    };
    let stream = match connect(&file) {
        Ok(stream) => stream,
        Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
            tracing::debug!(%error);
            remove(&file, owned)?;
            return Ok(None);
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            tracing::trace!(%error);
            return Ok(None);
        }
        Err(error) => {
            let reason = Error::Io(error);
            return Err(reason);
        }
    };
    match exchange(stream, &Request::Me)? {
        Response::Identity { agent } if agent.id == *id => {
            let found = Some(agent);
            Ok(found)
        }
        Response::Accepted | Response::Error { .. } | Response::Identity { .. } => {
            let name = id.0.clone();
            let mismatch = Error::Identity(name);
            Err(mismatch)
        }
    }
}

fn names(directory: &path::Path) -> Result<Vec<Id>, Error> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            tracing::trace!(%error);
            let empty = Vec::new();
            return Ok(empty);
        }
        Err(error) => {
            let reason = Error::Io(error);
            return Err(reason);
        }
    };
    let mut ids = Vec::new();
    for entry in entries {
        let name = entry?.file_name();
        if let Some(stem) = name.to_str().and_then(|file| file.strip_suffix(".sock")) {
            let text = stem.to_owned();
            let peer = id(text)?;
            ids.push(peer);
        }
    }
    ids.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(ids)
}

fn inspect(directory: &path::Path, id: Id) -> Option<Peer> {
    match find(directory, &id) {
        Ok(agent) => agent.map(Peer::Online),
        Err(error) => {
            let unreachable = Peer::Unreachable {
                error: error.to_string(),
                id,
            };
            Some(unreachable)
        }
    }
}

pub fn list(directory: &path::Path) -> Result<Vec<Peer>, Error> {
    let ids = names(directory)?;
    let peers = ids
        .into_iter()
        .filter_map(|id| inspect(directory, id))
        .collect();
    Ok(peers)
}

pub fn send(directory: &path::Path, draft: &str) -> Result<Queued, Error> {
    let draft: Draft = serde_json::from_str(draft)?;
    if draft.recipient_id == draft.sender_id {
        return Err(Error::Recipient);
    }
    let offline = || {
        let name = draft.recipient_id.0.clone();
        Error::Offline(name)
    };
    let agent = find(directory, &draft.recipient_id)?.ok_or_else(offline)?;
    let file = socket(directory, &agent.id);
    let stream = connect(&file)?;
    let elapsed = time::SystemTime::now()
        .duration_since(time::UNIX_EPOCH)
        .map_err(io::Error::other)?;
    let identifier = identity::create()?;
    let request = Request::Receive {
        instance_id: agent.instance_id,
        message: Box::new(Message {
            draft,
            id: id(identifier)?,
            sent_at: elapsed.as_millis().try_into().map_err(io::Error::other)?,
        }),
    };
    let response = exchange(stream, &request)?;
    match (request, response) {
        (Request::Receive { message, .. }, Response::Accepted) => Ok(Queued {
            message: *message,
            recipient_project_path: agent.project_path,
        }),
        _ => Err(Error::Closed),
    }
}
