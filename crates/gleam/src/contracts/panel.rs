use super::{Contract, Request as ContractRequest};
use crate::adapters::panel::modules;
pub use crate::adapters::panel::{Rows, Snapshot, Span};
use std::marker::PhantomData;

pub const VIEW: Contract<Snapshot, Option<Rows>> = Contract {
    modules,
    request: |data| {
        let data = Box::new(data);
        ContractRequest::Panel(data)
    },
    reply: PhantomData,
};
