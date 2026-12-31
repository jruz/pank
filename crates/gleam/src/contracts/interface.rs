use super::{Contract, Request as ContractRequest};
use crate::adapters::interface::modules;
pub use crate::adapters::interface::{Destination, Event, Interface, Prompt};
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
