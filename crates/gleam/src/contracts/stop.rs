use super::{Contract, Request as ContractRequest};
use crate::adapters::stop::modules;
pub use crate::adapters::stop::{Decision, Origin, Outcome, Reply, Request, Stop};
use std::marker::PhantomData;

pub const STOP_POLICY: Contract<Request, Reply> = Contract {
    modules,
    request: ContractRequest::Stop,
    reply: PhantomData,
};
