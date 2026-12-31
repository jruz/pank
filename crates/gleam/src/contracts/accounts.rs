use super::{Contract, Request as ContractRequest};
pub use crate::adapters::accounts::*;
use std::marker::PhantomData;

pub const ACCOUNTS: Contract<Request, Decision> = Contract {
    modules,
    request: ContractRequest::Accounts,
    reply: PhantomData,
};
