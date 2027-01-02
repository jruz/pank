use super::{Contract, Request as ContractRequest};
use crate::adapters::accounts::modules;
pub use crate::adapters::accounts::{
    AccountStatus, Availability, Decision, Effect, Event, Observed, Provider, Request,
};
use std::marker::PhantomData;

pub const ACCOUNTS: Contract<Request, Decision> = Contract {
    modules,
    request: ContractRequest::Accounts,
    reply: PhantomData,
};
