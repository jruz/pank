use super::{Contract, Request as ContractRequest};
use crate::adapters::status::modules;
pub use crate::adapters::status::{
    Billable, Cache, Hook, Measurement, Status, Usage, Window, counts, measure, zero,
};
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
