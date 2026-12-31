use std::{collections, mem};
use tokio::sync::watch;

enum Lifetime {
    Session,
    Turn,
}

struct Message {
    lifetime: Lifetime,
    rows: Vec<pank_gleam::contracts::chat::Node>,
    text: String,
}

#[derive(Default)]
struct Queue {
    messages: collections::VecDeque<Message>,
    running: Option<u64>,
}

#[derive(Clone, Default)]
pub struct Steering(watch::Sender<Queue>);

pub fn push(queue: &Steering, text: String) {
    let message = Message {
        lifetime: Lifetime::Session,
        rows: Vec::new(),
        text,
    };
    queue
        .0
        .send_modify(|pending| pending.messages.push_back(message));
}

pub fn push_to_turn(queue: &Steering, turn: u64, text: String) {
    let rows = Vec::new();
    push_cards_to_turn(queue, turn, text, rows);
}

pub fn push_cards_to_turn(
    queue: &Steering,
    turn: u64,
    text: String,
    rows: Vec<pank_gleam::contracts::chat::Node>,
) {
    queue.0.send_if_modified(|pending| {
        if pending.running != Some(turn) {
            return false;
        }
        let message = Message {
            lifetime: Lifetime::Turn,
            rows,
            text,
        };
        pending.messages.push_back(message);
        true
    });
}

pub fn begin_turn(queue: &Steering, turn: u64) {
    queue.0.send_modify(|pending| pending.running = Some(turn));
}

pub fn end_turn(queue: &Steering) {
    queue.0.send_modify(|pending| {
        pending.running = None;
        pending
            .messages
            .retain(|message| matches!(message.lifetime, Lifetime::Session));
    });
}

pub fn pop<Deliver>(queue: &Steering, deliver: Deliver)
where
    Deliver: FnOnce(String, Vec<pank_gleam::contracts::chat::Node>),
{
    queue.0.send_modify(|pending| {
        if let Some(message) = pending.messages.pop_front() {
            deliver(message.text, message.rows);
        }
    });
}

#[must_use]
pub fn waiting(queue: &Steering) -> usize {
    queue.0.borrow().messages.len()
}

#[must_use]
pub fn queued(queue: &Steering) -> collections::VecDeque<String> {
    queue
        .0
        .borrow()
        .messages
        .iter()
        .map(|message| message.text.clone())
        .collect()
}

#[must_use]
pub fn take(queue: &Steering) -> collections::VecDeque<String> {
    let mut taken = collections::VecDeque::new();
    queue
        .0
        .send_modify(|pending| taken = mem::take(&mut pending.messages));
    taken.into_iter().map(|message| message.text).collect()
}

pub async fn ready(queue: &Steering) {
    let mut messages = queue.0.subscribe();
    let arrival = messages.wait_for(|pending| !pending.messages.is_empty());
    if let Err(error) = arrival.await {
        tracing::error!(%error);
    }
}

#[cfg(test)]
mod tests {
    use crate::steering;

    #[test]
    fn cancelling_a_turn_preserves_session_order_and_rejects_late_delivery() {
        let queue = steering::Steering::default();
        let before = "before".to_string();
        steering::push(&queue, before);
        steering::begin_turn(&queue, 1);
        let cancelled = "cancelled".to_string();
        steering::push_to_turn(&queue, 1, cancelled);
        let during = "during".to_string();
        steering::push(&queue, during);
        assert_eq!(steering::queued(&queue), ["before", "cancelled", "during"]);

        steering::end_turn(&queue);
        assert_eq!(steering::queued(&queue), ["before", "during"]);
        let late = "late".to_string();
        steering::push_to_turn(&queue, 1, late);
        steering::begin_turn(&queue, 2);
        let stale = "stale".to_string();
        steering::push_to_turn(&queue, 1, stale);
        let current = "current".to_string();
        steering::push_to_turn(&queue, 2, current);
        assert_eq!(steering::take(&queue), ["before", "during", "current"]);
    }
}
