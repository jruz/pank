use super::{Contract, Request as ContractRequest};
pub use crate::adapters::interface::*;
use std::marker::PhantomData;

pub const VIEW: Contract<Prompt, Option<Interface>> = Contract {
    modules,
    request: ContractRequest::Interface,
    reply: PhantomData,
};

pub const FEEDBACK: Contract<Event, String> = Contract {
    modules,
    request: ContractRequest::Feedback,
    reply: PhantomData,
};
