use super::{Contract, Request as ContractRequest};
pub use crate::adapters::account::*;
use std::marker::PhantomData;

pub const HANDLER: Contract<Event, Effect> = Contract {
    modules,
    request: |event| {
        let data = Box::new(event);
        ContractRequest::Account(data)
    },
    reply: PhantomData,
};
