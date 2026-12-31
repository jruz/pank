use super::{Contract, Request as ContractRequest};
use crate::adapters::cache::modules;
pub use crate::adapters::cache::{Notice, Timing};
use std::marker::PhantomData;

pub const VIEW: Contract<Option<Timing>, Notice> = Contract {
    modules,
    request: ContractRequest::Cache,
    reply: PhantomData,
};
