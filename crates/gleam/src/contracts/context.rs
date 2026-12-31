use super::{Contract, Request as ContractRequest};
pub use crate::adapters::context::*;
use std::marker::PhantomData;

pub const POLICY: Contract<Event, Decision> = Contract {
    modules,
    request: |event| {
        let input = Input::Policy(event);
        let boxed = Box::new(input);
        ContractRequest::Context(boxed)
    },
    reply: PhantomData,
};

pub const VIEW: Contract<Overlay, Panel> = Contract {
    modules,
    request: |data| {
        let input = Input::View(data);
        let boxed = Box::new(input);
        ContractRequest::Context(boxed)
    },
    reply: PhantomData,
};
