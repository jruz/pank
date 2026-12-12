use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Debug, Default, Eq, PartialEq, serde::Deserialize)]
pub struct Conversation {
    pub cache_key: Option<String>,
    pub history: Vec<Value>,
    #[serde(skip)]
    pub instructions: crate::instructions::Snapshot,
    pub last_input_tokens: Option<u32>,
    #[serde(default)]
    pub omitted: BTreeSet<usize>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    include: bool,
    turn: usize,
}

impl Conversation {
    #[must_use]
    pub fn report(&self) -> String {
        let count = self.turns();
        let omitted = self
            .omitted
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "Context: {} of {count} turns active. Omitted: [{omitted}]",
            count.saturating_sub(self.omitted.len())
        )
    }

    pub fn select(&mut self, turn: usize, include: bool, completed: usize) -> String {
        if turn == 0 || turn > completed {
            return "Select a completed turn, numbered from 1.".to_owned();
        }
        if include {
            self.omitted.remove(&turn);
            format!("Restored turn {turn}")
        } else {
            self.omitted.insert(turn);
            format!("Omitted turn {turn}")
        }
    }

    pub fn select_tool(&mut self, arguments: &str) -> String {
        let Ok(selection) = serde_json::from_str::<Selection>(arguments) else {
            return "Expected an integer turn and a boolean include.".to_owned();
        };
        let completed = self.turns().saturating_sub(1);
        self.select(selection.turn, selection.include, completed)
    }

    #[must_use]
    pub fn turns(&self) -> usize {
        self.history.iter().filter(|item| user(item)).count()
    }

    // Number against the archive, never the filtered request. A call and its
    // output belong to the same user turn and cannot be separated by selection.
    #[must_use]
    pub fn working(&self) -> Vec<&Value> {
        let mut turn = 0_usize;
        self.history
            .iter()
            .filter(|item| {
                turn += usize::from(user(item));
                !self.omitted.contains(&turn)
            })
            .collect()
    }
}

fn user(item: &Value) -> bool {
    item.get("role").and_then(Value::as_str) == Some("user")
}
