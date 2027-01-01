use super::{Contract, Request as ContractRequest};
pub(crate) use crate::adapters::chat::Input;
pub use crate::adapters::chat::{
    Activity, ActivityOutput, ActivitySnapshot, CacheWindow, CallDetail, CallStatus,
    ConversationItem, ConversationOutput, ConversationSnapshot, DelegationKind, EditLine, Inline,
    LaunchCommand, LiveCall, LiveCallState, LiveOperation, MarkdownBlock, MessageRow,
    MessagesSnapshot, Moment, Node, Pause, RenderedItem, ResponseFrame, RestoredCallState,
    RestoredOperation, Retry, ScriptCall, SessionActivity, SettledOutcome, ShellOutput, Snippet,
    ToolCardItem, ToolMode, ToolPanel, ToolsOutput, ToolsSnapshot, WorkerCard, WorkerSettlement,
    WorkerState,
};
use crate::adapters::chat::{
    activity_modules, conversation_modules, messages_modules, tools_modules,
};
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
