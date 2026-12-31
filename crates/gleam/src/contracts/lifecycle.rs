use super::{Contract, Request as ContractRequest};
pub use crate::adapters::lifecycle::*;
use std::marker::PhantomData;

pub const LIFECYCLE: Contract<Request, Reply> = Contract {
    modules,
    request: ContractRequest::Lifecycle,
    reply: PhantomData,
};
