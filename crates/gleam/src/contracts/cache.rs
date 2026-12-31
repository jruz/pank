use super::{Contract, Request as ContractRequest};
pub use crate::adapters::cache::*;
use std::marker::PhantomData;

pub const VIEW: Contract<Option<Timing>, Notice> = Contract {
    modules,
    request: ContractRequest::Cache,
    reply: PhantomData,
};
