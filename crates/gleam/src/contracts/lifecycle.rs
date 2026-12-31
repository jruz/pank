use super::{Contract, Request as ContractRequest};
use crate::adapters::lifecycle::modules;
pub use crate::adapters::lifecycle::{HookEvent, HookOutput, Judgment, Plan, Reply, Request};
use std::marker::PhantomData;

pub const LIFECYCLE: Contract<Request, Reply> = Contract {
    modules,
    request: ContractRequest::Lifecycle,
    reply: PhantomData,
};
