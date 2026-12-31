use super::{Contract, Request as ContractRequest};
use crate::adapters::theme::modules;
pub use crate::adapters::theme::{Attribute, Theme};
use std::marker::PhantomData;

pub const VIEW: Contract<(), Option<Theme>> = Contract {
    modules,
    request: |()| ContractRequest::Theme,
    reply: PhantomData,
};
