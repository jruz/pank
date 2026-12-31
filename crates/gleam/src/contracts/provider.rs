use super::{Contract, Request as ContractRequest};
pub use crate::adapters::provider::*;
use std::marker::PhantomData;

pub const POLICY: Contract<Event, Reply> = Contract {
    modules,
    request: |event| {
        let data = Box::new(event);
        ContractRequest::Provider(data)
    },
    reply: PhantomData,
};
