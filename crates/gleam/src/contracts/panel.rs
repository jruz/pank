use super::{Contract, Request as ContractRequest};
pub use crate::adapters::panel::*;
use std::marker::PhantomData;

pub const VIEW: Contract<Snapshot, Option<Rows>> = Contract {
    modules,
    request: |data| {
        let data = Box::new(data);
        ContractRequest::Panel(data)
    },
    reply: PhantomData,
};
