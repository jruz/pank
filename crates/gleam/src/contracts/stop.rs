use super::{Contract, Request as ContractRequest};
pub use crate::adapters::stop::*;
use std::marker::PhantomData;

pub const STOP_POLICY: Contract<Request, Reply> = Contract {
    modules,
    request: ContractRequest::Stop,
    reply: PhantomData,
};
