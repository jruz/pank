use serde::{Deserialize, Serialize};
use std::time::Duration;

pub type Imports = std::collections::BTreeMap<String, String>;

#[derive(Serialize, Deserialize)]
pub struct Module {
    pub name: String,
    pub source: String,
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

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Profile {
    pub prelude: Duration,
    pub parse: Duration,
    pub imports: Duration,
    pub check: Duration,
    pub lower: Duration,
    pub checked: Vec<String>,
}

pub(crate) const FACTS: &str = include_str!("../../../extensions/src/pank/facts.gleam");

pub fn module(name: &str, source: &str) -> Module {
    Module {
        name: name.into(),
        source: source.into(),
    }
}

pub(super) fn modal_module() -> Module {
    let source = include_str!("../../../extensions/src/pank/modal.gleam");
    module("pank/modal", source)
}

pub(super) fn list_module() -> Module {
    let source = include_str!("../../../extensions/src/pank/list.gleam");
    module("pank/list", source)
}
