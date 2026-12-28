use serde::{Deserialize, Deserializer, Serialize, de};
use std::num::NonZeroU16;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Expected a nonblank identifier without control characters")]
    Identifier,
    #[error("Expected a positive terminal width")]
    Width,
    #[error("Expected a nonblank command without NUL bytes")]
    Command,
}

fn identifier(value: String) -> Result<String, Error> {
    if value.trim().is_empty() || value.contains(char::is_control) {
        return Err(Error::Identifier);
    }
    Ok(value)
}

fn read_id<'de, D: Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    let value = String::deserialize(input)?;
    identifier(value).map_err(de::Error::custom)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderId(#[serde(deserialize_with = "read_id")] String);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelId(#[serde(deserialize_with = "read_id")] String);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Columns(NonZeroU16);

#[derive(Debug, PartialEq, Eq)]
pub struct ExtensionId(String);

pub fn extension(name: String) -> Result<ExtensionId, Error> {
    identifier(name).map(ExtensionId)
}

pub fn provider(name: String) -> Result<ProviderId, Error> {
    identifier(name).map(ProviderId)
}

pub fn model(name: String) -> Result<ModelId, Error> {
    identifier(name).map(ModelId)
}

pub fn columns(width: u16) -> Result<Columns, Error> {
    NonZeroU16::new(width).map(Columns).ok_or(Error::Width)
}

pub fn provider_name(id: &ProviderId) -> &str {
    &id.0
}

pub fn model_name(id: &ModelId) -> &str {
    &id.0
}

pub fn width(columns: &Columns) -> u16 {
    columns.0.get()
}

pub fn extension_name(id: &ExtensionId) -> &str {
    &id.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Facts {
    pub provider: ProviderId,
    pub model: ModelId,
    pub width: Columns,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Event {
    Selected(ProviderId, ModelId),
    Resized(Columns),
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Effect {
    Select(ProviderId, ModelId),
    Shell(Command),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Command(#[serde(deserialize_with = "read_command")] String);

fn read_command<'de, D: Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    let value = String::deserialize(input)?;
    command(value)
        .map(|command| command.0)
        .map_err(de::Error::custom)
}

pub fn command(value: String) -> Result<Command, Error> {
    if value.trim().is_empty() || value.contains('\0') {
        return Err(Error::Command);
    }
    let command = Command(value);
    Ok(command)
}

pub fn command_text(command: &Command) -> &str {
    &command.0
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Hook {
    Pending(String),
    Success(String),
    Failure(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub used: f64,
    pub minutes: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    pub input: Option<u32>,
    pub cached: Option<u32>,
    pub missed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub facts: Facts,
    pub label: String,
    pub effort: String,
    pub modes: Vec<String>,
    pub context: Option<u32>,
    pub usage: Option<Usage>,
    pub short: Option<Window>,
    pub long: Option<Window>,
    pub state: String,
    pub phase: String,
    pub path: String,
    pub has_input: bool,
    pub processes: usize,
    pub worker_jobs: usize,
    pub agents: usize,
    pub hook: Option<Hook>,
    pub account: Option<String>,
    pub unread: Option<i64>,
    pub watches: Vec<bool>,
    pub plan: Option<Plan>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub state: String,
    pub completed: Option<i64>,
    pub total: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cell {
    pub width: Option<u16>,
    pub text: String,
    pub overflow: String,
}
pub type Rows = Vec<Vec<Cell>>;
