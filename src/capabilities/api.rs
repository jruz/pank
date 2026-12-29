use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};

static CAN_CONTINUE: AtomicBool = AtomicBool::new(false);

pub fn publish(facts: &Value) {
    let has_input = matches!(
        facts
            .get("session")
            .and_then(|session| session.get("has-user-input"))
            .and_then(Value::as_bool),
        Some(true)
    );
    let no_pauses = facts
        .get("pauses")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);
    CAN_CONTINUE.store(has_input && no_pauses, Ordering::Relaxed);
}

#[must_use]
pub fn can_continue() -> bool {
    CAN_CONTINUE.load(Ordering::Relaxed)
}
