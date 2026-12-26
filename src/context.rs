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

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct Turn {
    pub bytes: usize,
    pub included: bool,
    pub number: usize,
    pub text: String,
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
pub fn unanswered(conversation: &Conversation) -> usize {
    conversation
        .history
        .iter()
        .rposition(|item| {
            let role = item.get("role").and_then(Value::as_str);
            !matches!(role, Some("user" | "developer"))
        })
        .map_or(0, |index| index + 1)
}

pub fn hand_off(conversation: &mut Conversation, answered: usize, pointer: &str) {
    let past = conversation.history.iter().take(answered);
    let finished = past.filter(|item| user(item)).count();
    conversation.omitted = (1..=finished).collect();
    conversation
        .notice_starts
        .retain(|index| *index >= answered);
    let index = conversation.history.len();
    conversation.notice_starts.insert(index);
    conversation
        .history
        .push(serde_json::json!({"role":"developer","content":pointer}));
    conversation.last_input_tokens = None;
}

#[must_use]
pub fn turns(conversation: &Conversation) -> usize {
    conversation
        .history
        .iter()
        .filter(|item| user(item))
        .count()
}

#[must_use]
pub fn text(content: &Value) -> String {
    if let Some(value) = content.as_str() {
        return value.to_owned();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part.get("text")?.as_str())
        .collect()
}

#[must_use]
pub fn headline(item: &Value) -> String {
    let message = item
        .get("content")
        .map(text)
        .into_iter()
        .collect::<String>();
    message.trim_start().lines().take(1).collect()
}

#[must_use]
pub fn outline(conversation: &Conversation) -> Vec<Turn> {
    let mut rows = Vec::<Turn>::new();
    let mut attached = false;
    for (index, item) in conversation.history.iter().enumerate() {
        if user(item) {
            let number = rows.len() + 1;
            rows.push(Turn {
                bytes: 0,
                included: !conversation.omitted.contains(&number),
                number,
                text: headline(item),
            });
            attached = true;
        }
        if conversation.notice_starts.contains(&index) {
            attached = false;
        }
        if attached && let Some(turn) = rows.last_mut() {
            turn.bytes += item.to_string().len();
        }
    }
    rows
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

#[must_use]
pub fn user(item: &Value) -> bool {
    item.get("role").and_then(Value::as_str) == Some("user")
}
