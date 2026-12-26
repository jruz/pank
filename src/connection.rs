use crate::transport::Transport;
use std::time::Duration;

#[derive(Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Connection {
    Process {
        arguments: Vec<String>,
        command: String,
        keys: Vec<String>,
    },
    Remote(Transport),
}

#[derive(Clone, PartialEq, Eq)]
pub struct Declaration {
    pub connection: Connection,
    pub name: String,
    pub startup: Duration,
}
