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
    Agent,
    Budget,
    Handoff,
    Manual,
    NextMessage,
    Reference(String),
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

#[derive(Default)]
pub struct Outline {
    pub bytes: usize,
    pub reference: Option<usize>,
    pub reopened: bool,
    pub rows: Vec<Turn>,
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
    let snapshot = outline(conversation);
    let count = snapshot.rows.len();
    let active = snapshot.rows.iter().filter(|row| row.included).count();
    let omitted = snapshot
        .rows
        .iter()
        .filter(|row| !row.included)
        .map(|row| row.number.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    format!("Context: {active} of {count} turns active. Omitted: [{omitted}]")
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
pub fn fork_before(source: &Conversation, prompt: usize, original: &str) -> Option<Conversation> {
    let (end, item) = source
        .history
        .iter()
        .enumerate()
        .filter(|(_, item)| user(item) && item.get("display_badges").is_none())
        .nth(prompt)?;
    if text(item.get("content")?) != original {
        return None;
    }
    let history = source.history.iter().take(end).cloned().collect();
    let mut branch = Conversation {
        cache_key: source.cache_key.clone(),
        history,
        ..Conversation::default()
    };
    let completed = turns(&branch);
    branch.omitted = source.omitted.range(..=completed).copied().collect();
    branch.notice_starts = source.notice_starts.range(..end).copied().collect();
    branch.compaction = source
        .compaction
        .as_ref()
        .filter(|cut| cut.through < end)
        .cloned();
    branch.journal.source.clone_from(&source.saved_id);
    branch.journal.records = source
        .journal
        .records
        .range(..end)
        .map(|(index, record)| (*index, record.clone()))
        .collect();
    Some(branch)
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
pub fn outline(conversation: &Conversation) -> Outline {
    let mut result = Outline::default();
    visit(conversation, |item, owner, included, reference| {
        let bytes = crate::images::text_size(item);
        if included {
            result.bytes += bytes;
        }
        if reference && included {
            result.reference = Some(bytes);
        }
        let Some(number) = owner else { return };
        if user(item) {
            result.rows.push(Turn {
                number,
                included,
                bytes: 0,
                text: headline(item),
            });
        }
        if let Some(row) = result.rows.last_mut()
            && row.number == number
        {
            row.bytes += bytes;
        }
    });
    result
}

#[must_use]
pub fn working(conversation: &Conversation) -> Vec<&Value> {
    let mut selected = Vec::new();
    visit(conversation, |item, _, included, reference| {
        if included {
            if reference {
                selected.insert(0, item);
            } else {
                selected.push(item);
            }
        }
    });
    selected
}

fn visit<'history>(
    conversation: &'history Conversation,
    mut emit: impl FnMut(&'history Value, Option<usize>, bool, bool),
) {
    let mut turn: usize = 0;
    let mut owner = None;
    let mut included = true;
    let mut calls = std::collections::HashMap::new();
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
                emit(item, None, true, true);
            }
            included = true;
            owner = None;
            continue;
        }
        if user(item) {
            turn += 1;
            owner = Some(turn);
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
            owner = None;
            included = true;
        }
        if let Some(record) = conversation.journal.records.get(&index)
            && let Some(id) = record.get("callId").and_then(Value::as_str)
        {
            if record.get("type").and_then(Value::as_str) == Some("tool_call") {
                calls.insert(id, (owner, included));
            } else {
                if let Some((origin, active)) = calls.remove(id) {
                    emit(item, origin, active, false);
                }
                continue;
            }
        }
        emit(item, owner, included, false);
    }
}

#[must_use]
pub fn user(item: &Value) -> bool {
    item.get("role").and_then(Value::as_str) == Some("user")
}

#[cfg(test)]
mod tests {
    use super::{Conversation, hand_off, outline, projection, select, working};
    use serde_json::json;
    use std::collections::BTreeSet;

    #[test]
    fn forks_before_and_after_a_summary_keep_only_the_selected_prefix() {
        let mut source = Conversation {
            saved_id: Some("source".into()),
            cache_key: Some("prefix".into()),
            history: vec![
                json!({"role":"user","content":"first"}),
                json!({"role":"assistant","content":"old answer"}),
                json!({"role":"user","content":"again"}),
            ],
            ..Conversation::default()
        };
        source.omitted.insert(1);
        let cut = projection(&source, 3, BTreeSet::new());
        hand_off(
            &mut source,
            cut,
            json!({"role":"developer","content":"summary"}),
        );
        source
            .history
            .push(json!({"role":"user","content":"again"}));
        let early = super::fork_before(&source, 1, "again").expect("earlier prompt");
        assert_eq!(early.history.len(), 2);
        assert!(early.compaction.is_none());
        assert_eq!(early.omitted, source.omitted);
        assert!(early.saved_id.is_none());
        assert_eq!(early.cache_key, source.cache_key);
        assert_eq!(early.journal.source, source.saved_id);
        let recent = super::fork_before(&source, 2, "again").expect("later prompt");
        assert_eq!(recent.history.len(), 4);
        assert!(recent.compaction.is_some());
        assert!(super::fork_before(&source, 0, "again").is_none());
        assert_eq!(source.history.len(), 5);
    }

    #[test]
    fn context_after_splits_tracks_only_the_current_reference_and_turns() {
        let mut conversation = Conversation::default();
        for number in [1_usize, 2] {
            let old = json!({"role":"user","content":"archived"});
            conversation.history.push(old);
            let end = conversation.history.len();
            let roles = BTreeSet::new();
            let cut = projection(&conversation, end, roles);
            let reference =
                json!({"role":"developer","content":"summary","inline_context":[number]});
            hand_off(&mut conversation, cut, reference);
        }
        let recent = json!({"role":"user","content":"recent"});
        conversation.history.push(recent);
        let initial = outline(&conversation);
        assert_eq!(initial.rows.len(), 1);
        let row = initial.rows.first().expect("visible turn");
        assert_eq!(row.number, 3);
        assert_eq!(row.text, "recent");
        let bytes = initial.reference.expect("current reference");
        assert_eq!(initial.bytes, bytes + row.bytes);
        select(&mut conversation, 3, false, 3);
        let omitted = outline(&conversation);
        assert_eq!(omitted.bytes, bytes);
        assert!(!omitted.rows.first().expect("restorable").included);
        select(&mut conversation, 3, true, 3);
        let expected = working(&conversation)
            .into_iter()
            .map(crate::images::text_size)
            .sum::<usize>();
        assert_eq!(initial.bytes, expected);
    }
}
