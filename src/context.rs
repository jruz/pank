use crate::{acp, digest, process, provider::Provider};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Mark {
    pub digest: String,
    pub length: usize,
    pub omitted: BTreeSet<usize>,
}

#[derive(Debug)]
pub enum AttachmentSession {
    Acp(Box<acp::State>),
    Process(process::Launch),
}

#[derive(Debug)]
pub struct Attachment {
    pub mark: Mark,
    pub process: process::Process,
    pub provider: Provider,
    pub session: AttachmentSession,
    pub settled: bool,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Compaction {
    notices_from: usize,
    roles: BTreeSet<String>,
    superseded: BTreeSet<usize>,
    through: usize,
}

#[derive(Debug)]
pub enum Compact {
    Agent(CompactArgs),
    Expired,
    Handoff,
    Manual,
    Reference(String),
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompactArgs {
    pub note: Option<String>,
}

#[derive(Debug, Default, serde::Deserialize)]
pub struct Conversation {
    #[serde(skip)]
    pub attachment: Option<Box<Attachment>>,
    pub cache_key: Option<String>,
    #[serde(skip)]
    pub compact: Option<Compact>,
    pub compaction: Option<Compaction>,
    #[serde(skip)]
    pub experiment: Option<crate::experiment::Recorder>,
    pub history: Vec<Value>,
    #[serde(skip)]
    pub instructions: crate::instructions::Snapshot,
    #[serde(skip)]
    pub javascript: crate::javascript_store::Store,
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
    pub publication: Option<Pending>,
    #[serde(skip)]
    pub saved_id: Option<String>,
    #[serde(skip)]
    pub scripts: crate::javascript::Scripts,
}

#[derive(Debug)]
pub struct Pending {
    pub events: usize,
    pub length: usize,
    pub projection: Option<(Compaction, Value)>,
    pub task:
        tokio::task::JoinHandle<Result<(String, crate::journal::Stamp), crate::journal::Error>>,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct Turn {
    pub bytes: usize,
    pub included: bool,
    pub number: usize,
    pub text: String,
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
    if conversation
        .compaction
        .as_ref()
        .is_some_and(|cut| earlier.length <= cut.through)
    {
        return false;
    }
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

#[must_use]
pub fn valid_projection(conversation: &Conversation) -> bool {
    conversation.compaction.as_ref().is_none_or(|cut| {
        cut.notices_from <= cut.through
            && conversation
                .history
                .get(cut.through)
                .is_some_and(|item| item.get("role").and_then(Value::as_str) == Some("developer"))
    })
}

#[must_use]
pub fn projection(
    conversation: &Conversation,
    answered: usize,
    roles: BTreeSet<String>,
) -> Compaction {
    let superseded = conversation
        .compaction
        .iter()
        .flat_map(|cut| cut.superseded.iter().copied().chain([cut.through]))
        .collect();
    Compaction {
        notices_from: answered,
        roles,
        superseded,
        through: conversation.history.len(),
    }
}

fn visible(cut: &Compaction, index: usize, item: &Value) -> bool {
    if index >= cut.through {
        return true;
    }
    match item.get("role").and_then(Value::as_str) {
        Some("developer") => index >= cut.notices_from && !cut.superseded.contains(&index),
        Some("user") if index >= cut.notices_from => true,
        Some(role) => cut.roles.contains(role),
        None => false,
    }
}

pub fn projected<'history>(
    conversation: &'history Conversation,
    cut: &'history Compaction,
) -> impl Iterator<Item = &'history Value> {
    let history = conversation.history.iter().enumerate();
    history.filter_map(move |(index, item)| visible(cut, index, item).then_some(item))
}

pub fn hand_off(conversation: &mut Conversation, cut: Compaction, pointer: Value) {
    conversation.notice_starts.insert(cut.through);
    conversation.compaction = Some(cut);
    conversation.history.push(pointer);
    conversation.last_input_tokens = None;
    conversation.attachment = None;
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
            turn.bytes += crate::images::text_size(item);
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
    let mut selected = Vec::new();
    for (index, item) in conversation.history.iter().enumerate() {
        if let Some(turns) = item.get("inline_context").and_then(Value::as_array)
            && conversation
                .compaction
                .as_ref()
                .is_some_and(|cut| cut.through == index)
        {
            if !turns.iter().any(|number| {
                conversation
                    .omitted
                    .iter()
                    .any(|omitted| number == *omitted)
            }) {
                selected.insert(0, item);
            }
            included = true;
            continue;
        }
        if user(item) {
            turn += 1;
            included = !conversation.omitted.contains(&turn);
        }
        if conversation
            .compaction
            .as_ref()
            .is_some_and(|cut| !visible(cut, index, item))
        {
            continue;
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
                if calls.remove(id).is_some_and(|active| active) {
                    selected.push(item);
                }
                continue;
            }
        }
        if included {
            selected.push(item);
        }
    }
    selected
}

#[must_use]
pub fn user(item: &Value) -> bool {
    item.get("role").and_then(Value::as_str) == Some("user")
}
