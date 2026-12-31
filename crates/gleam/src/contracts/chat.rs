use super::{Contract, Request as ContractRequest};
pub use crate::adapters::chat::*;
use std::marker::PhantomData;

pub const CONVERSATION: Contract<ConversationSnapshot, Option<ConversationOutput>> = Contract {
    modules: conversation_modules,
    request: |data| {
        let input = Input::Conversation(data);
        let request = Box::new(input);
        ContractRequest::Chat(request)
    },
    reply: PhantomData,
};

pub const MESSAGES: Contract<MessagesSnapshot, Option<Vec<MessageRow>>> = Contract {
    modules: messages_modules,
    request: |data| {
        let input = Input::Messages(data);
        let request = Box::new(input);
        ContractRequest::Chat(request)
    },
    reply: PhantomData,
};

pub const ACTIVITY: Contract<Activity, Option<ActivityOutput>> = Contract {
    modules: activity_modules,
    request: |data| {
        let input = Input::Activity(data);
        let request = Box::new(input);
        ContractRequest::Chat(request)
    },
    reply: PhantomData,
};

pub const TOOLS: Contract<ToolsSnapshot, Option<ToolsOutput>> = Contract {
    modules: tools_modules,
    request: |data| {
        let input = Input::Tools(data);
        let request = Box::new(input);
        ContractRequest::Chat(request)
    },
    reply: PhantomData,
};
