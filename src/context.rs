use crate::{digest, process, provider::Provider};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Mark {
    pub digest: String,
    pub length: usize,
    pub omitted: BTreeSet<usize>,
}

#[derive(Debug)]
pub struct Attachment {
    pub launch: process::Launch,
    pub mark: Mark,
    pub process: process::Process,
    pub provider: Provider,
    pub settled: bool,
}

#[derive(Debug, Default, serde::Deserialize)]
pub struct Conversation {
    #[serde(skip)]
    pub attachment: Option<Box<Attachment>>,
    pub cache_key: Option<String>,
    pub history: Vec<Value>,
    #[serde(skip)]
    pub instructions: crate::instructions::Snapshot,
    #[serde(skip)]
    pub journal: crate::journal::Journal,
    pub last_input_tokens: Option<u32>,
    #[serde(default)]
    pub notice_starts: BTreeSet<usize>,
    #[serde(default)]
    pub omitted: BTreeSet<usize>,
    #[serde(default)]
    pub pending_notices: Vec<String>,
    #[serde(skip)]
    pub saved_id: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    include: bool,
    turn: usize,
}

#[must_use]
pub fn mark(conversation: &Conversation, length: usize) -> Mark {
    let hash = conversation
        .history
        .iter()
        .take(length)
        .fold(digest::SEED, |seed, item| {
            let line = format!("{item}\n");
            digest::extend(seed, &line)
        });
    Mark {
        digest: digest::hex(hash),
        length,
        omitted: conversation.omitted.clone(),
    }
}

#[must_use]
pub fn extends(conversation: &Conversation, earlier: &Mark) -> bool {
    earlier.length <= conversation.history.len() && mark(conversation, earlier.length) == *earlier
}

#[must_use]
pub fn report(conversation: &Conversation) -> String {
    let count = turns(conversation);
    let omitted = conversation
        .omitted
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "Context: {} of {count} turns active. Omitted: [{omitted}]",
        count.saturating_sub(conversation.omitted.len())
    )
}

pub fn select(
    conversation: &mut Conversation,
    turn: usize,
    include: bool,
    completed: usize,
) -> String {
    if turn == 0 || turn > completed {
        return "Select a completed turn, numbered from 1.".to_owned();
    }
    if include {
        conversation.omitted.remove(&turn);
        format!("Restored turn {turn}")
    } else {
        conversation.omitted.insert(turn);
        format!("Omitted turn {turn}")
    }
}

pub fn select_tool(conversation: &mut Conversation, arguments: &str) -> (String, bool) {
    let Ok(selection) = serde_json::from_str::<Selection>(arguments) else {
        return (
            "Expected an integer turn and a boolean include.".to_owned(),
            false,
        );
    };
    let completed = turns(conversation).saturating_sub(1);
    let valid = (1..=completed).contains(&selection.turn);
    let message = select(conversation, selection.turn, selection.include, completed);
    (message, valid)
}

#[must_use]
pub fn turns(conversation: &Conversation) -> usize {
    conversation
        .history
        .iter()
        .filter(|item| user(item))
        .count()
}

// Number against the archive, never the filtered request. A call and its
// output belong to the same user turn and cannot be separated by selection.
#[must_use]
pub fn working(conversation: &Conversation) -> Vec<&Value> {
    let mut turn: usize = 0;
    let mut included = true;
    let mut calls = std::collections::HashMap::new();
    conversation
        .history
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            if user(item) {
                turn += 1;
                included = !conversation.omitted.contains(&turn);
            }
            if conversation.notice_starts.contains(&index) {
                included = true;
            }
            if let Some(record) = conversation.journal.records.get(&index)
                && let Some(id) = record.get("callId").and_then(Value::as_str)
            {
                if record.get("type").and_then(Value::as_str) == Some("tool_call") {
                    calls.insert(id, included);
                } else {
                    return calls
                        .remove(id)
                        .is_some_and(|selected| selected)
                        .then_some(item);
                }
            }
            included.then_some(item)
        })
        .collect()
}

fn user(item: &Value) -> bool {
    item.get("role").and_then(Value::as_str) == Some("user")
}
