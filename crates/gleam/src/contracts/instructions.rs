use super::{Contract, Request as ContractRequest};
use crate::adapters::instructions::modules;
pub use crate::adapters::instructions::{Order, Reply, Request, SelectedSkill, Skill};
use std::marker::PhantomData;

pub const INSTRUCTIONS: Contract<Request, Reply> = Contract {
    modules,
    request: ContractRequest::Instructions,
    reply: PhantomData,
};
