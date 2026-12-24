use std::collections;
use tokio::sync::watch;

#[derive(Clone, Default)]
pub struct Steering(watch::Sender<collections::VecDeque<String>>);

pub fn push(queue: &Steering, message: String) {
    queue.0.send_modify(|messages| messages.push_back(message));
}

pub fn pop<Deliver>(queue: &Steering, deliver: Deliver)
where
    Deliver: FnOnce(String),
{
    queue.0.send_modify(|messages| {
        if let Some(message) = messages.pop_front() {
            deliver(message);
        }
    });
}

#[must_use]
pub fn waiting(queue: &Steering) -> usize {
    queue.0.borrow().len()
}

#[must_use]
pub fn queued(queue: &Steering) -> collections::VecDeque<String> {
    queue.0.borrow().clone()
}

#[must_use]
pub fn take(queue: &Steering) -> collections::VecDeque<String> {
    let empty = collections::VecDeque::new();
    queue.0.send_replace(empty)
}

pub async fn ready(queue: &Steering) {
    let mut messages = queue.0.subscribe();
    let arrival = messages.wait_for(|pending| !pending.is_empty());
    if let Err(error) = arrival.await {
        tracing::error!(%error);
    }
}
