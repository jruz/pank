use super::{Contract, Request as ContractRequest};
pub use crate::adapters::instructions::*;
use std::marker::PhantomData;

pub const INSTRUCTIONS: Contract<Request, Reply> = Contract {
    modules,
    request: ContractRequest::Instructions,
    reply: PhantomData,
};
