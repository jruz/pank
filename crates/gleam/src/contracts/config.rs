use super::{Contract, Request as ContractRequest};
pub use crate::adapters::config::*;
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
