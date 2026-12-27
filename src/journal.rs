use crate::{
    operation::{self, Calls},
    requests, runtime,
};
use serde_json::Value;
use std::{collections, io, path::PathBuf, time};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Ambiguous session ID {0}; use a longer prefix")]
    Ambiguous(String),
    #[error("Session changed; resume before appending")]
    Conflict,
    #[error("Session checkpoint already exists: {0}")]
    Exists(String),
    #[error("Invalid session id")]
    InvalidId,
    #[error("Invalid session metadata")]
    InvalidSession,
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Join(#[from] tokio::task::JoinError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("No saved conversation in this project")]
    NotFound,
    #[error(transparent)]
    Offset(#[from] std::num::TryFromIntError),
    #[error(transparent)]
    Operation(#[from] operation::Error),
    #[error(transparent)]
    Random(#[from] getrandom::Error),
    #[error(transparent)]
    Runtime(#[from] runtime::Error),
    #[error(transparent)]
    Time(#[from] time::SystemTimeError),
    #[error("No session {0} in this project")]
    Unknown(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Target {
    pub id: String,
    pub project: String,
    pub root: PathBuf,
}
#[derive(Debug, Default)]
pub struct Journal {
    pub events: Vec<Value>,
    pub extensions: Vec<Value>,
    pub length: usize,
    pub operations: Calls,
    pub pending: Option<Pending>,
    pub records: collections::BTreeMap<usize, Value>,
    pub requests: Vec<requests::Record>,
    pub restored: usize,
    pub revision: Option<String>,
    pub source: Option<String>,
    pub stamp: Option<Stamp>,
    pub target: Option<Target>,
    pub tip: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stamp(pub u64, pub u64, pub u64, pub i64, pub i64);

#[derive(Debug)]
pub struct Pending {
    pub events: usize,
    pub length: usize,
    pub task: tokio::task::JoinHandle<Result<(String, Stamp), Error>>,
}
