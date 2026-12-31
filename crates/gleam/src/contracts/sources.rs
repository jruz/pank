use super::{Contract, Request as ContractRequest};
pub use crate::adapters::sources::*;
use std::marker::PhantomData;

pub const VIEW: Contract<Vec<File>, Option<Publication>> = Contract {
    modules,
    request: ContractRequest::Sources,
    reply: PhantomData,
};
