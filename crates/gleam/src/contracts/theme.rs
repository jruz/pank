use super::{Contract, Request as ContractRequest};
pub use crate::adapters::theme::*;
use std::marker::PhantomData;

pub const VIEW: Contract<(), Option<Theme>> = Contract {
    modules,
    request: |()| ContractRequest::Theme,
    reply: PhantomData,
};
