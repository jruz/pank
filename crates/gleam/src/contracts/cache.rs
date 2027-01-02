use super::{Contract, Request as ContractRequest};
use crate::adapters::cache::modules;
pub use crate::adapters::cache::{NextContext, SessionContext, Timing};
use std::marker::PhantomData;

pub const VIEW: Contract<SessionContext, NextContext> = Contract {
    modules,
    request: ContractRequest::Cache,
    reply: PhantomData,
};
