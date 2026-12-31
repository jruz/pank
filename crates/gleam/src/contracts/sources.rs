use super::{Contract, Request as ContractRequest};
use crate::adapters::sources::modules;
pub use crate::adapters::sources::{Fact, Facts, File, Publication, State};
use std::marker::PhantomData;

pub const VIEW: Contract<Vec<File>, Option<Publication>> = Contract {
    modules,
    request: ContractRequest::Sources,
    reply: PhantomData,
};
