use super::{Contract, Request as ContractRequest};
use crate::adapters::account::modules;
pub use crate::adapters::account::{Effect, Event, Stage};
use std::marker::PhantomData;

pub const HANDLER: Contract<Event, Effect> = Contract {
    modules,
    request: |event| {
        let data = Box::new(event);
        ContractRequest::Account(data)
    },
    reply: PhantomData,
};
