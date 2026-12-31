use super::{Contract, Request as ContractRequest};
pub use crate::adapters::status::*;
use crate::domain::Rows;
use std::marker::PhantomData;

pub const VIEW: Contract<Status, Rows> = Contract {
    modules,
    reply: PhantomData,
    request: |data| {
        let data = Box::new(data);
        ContractRequest::Status(data)
    },
};
