use super::{Contract, Request as ContractRequest};
use crate::adapters::provider::modules;
pub use crate::adapters::provider::{
    Authentication, Build, Event, Interface, Limit, Model, Profile, Reply, State, Stream, Window,
    WindowSlot,
};
use std::marker::PhantomData;

pub const POLICY: Contract<Event, Reply> = Contract {
    modules,
    request: |event| {
        let data = Box::new(event);
        ContractRequest::Provider(data)
    },
    reply: PhantomData,
};
