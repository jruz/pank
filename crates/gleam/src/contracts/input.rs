use super::{Contract, Request as ContractRequest};
pub use crate::adapters::input::*;
use std::marker::PhantomData;
use std::sync::Arc;

pub const VIEW: Contract<Facts, Arc<View>> = Contract {
    modules,
    request: |facts| {
        let data = Box::new(facts);
        ContractRequest::Input(data)
    },
    reply: PhantomData,
};
