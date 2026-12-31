use super::{Contract, Request as ContractRequest};
pub use crate::adapters::config::{
    AgentsMd, ConfiguredPreset, ContextOverride, FastMapping, McpAuth, McpConnection, McpServer,
    ModelReply, ModelRequest, ModelSpec, Preference, Preset, ProviderCatalog, SavedCatalog,
    SelectionAction, SelectionOutcome, Settings, SkillDiscovery, Subagent,
};
use crate::adapters::config::{config_modules, models_modules};
use std::marker::PhantomData;

pub const CONFIG: Contract<(), Settings> = Contract {
    modules: config_modules,
    request: |()| ContractRequest::Config,
    reply: PhantomData,
};

pub const MODELS: Contract<ModelRequest, ModelReply> = Contract {
    modules: models_modules,
    request: ContractRequest::Models,
    reply: PhantomData,
};
