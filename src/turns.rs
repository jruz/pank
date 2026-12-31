use crate::context::Turn;
use std::collections::BTreeMap;

pub type Selections = BTreeMap<usize, bool>;

#[derive(Default)]
pub struct Manager {
    cursor: usize,
    notice: String,
    pending: Selections,
    rows: Vec<Turn>,
}

use pank_gleam::contracts::context::{Card, Heading, Overlay};

#[must_use]
pub fn manager(rows: Vec<Turn>) -> Manager {
    Manager {
        rows,
        ..Manager::default()
    }
}

fn last(manager: &Manager) -> usize {
    manager.rows.len().saturating_sub(1)
}

pub fn refresh(manager: &mut Manager, rows: Vec<Turn>) {
    manager.pending.retain(|number, include| {
        rows.iter()
            .any(|turn| turn.number == *number && turn.included != *include)
    });
    manager.rows = rows;
    let limit = last(manager);
    manager.cursor = manager.cursor.min(limit);
}

pub fn warn(manager: &mut Manager, notice: String) {
    manager.notice = notice;
}

pub fn shift(manager: &mut Manager, up: usize, down: usize) {
    let lowered = manager.cursor.saturating_sub(up) + down;
    let limit = last(manager);
    manager.cursor = lowered.min(limit);
}

pub fn first(manager: &mut Manager) {
    manager.cursor = 0;
}

pub fn end(manager: &mut Manager) {
    manager.cursor = last(manager);
}

pub fn toggle(manager: &mut Manager) {
    manager.notice.clear();
    let Some(turn) = manager.rows.get(manager.cursor) else {
        return;
    };
    if manager.pending.remove(&turn.number).is_none() {
        manager.pending.insert(turn.number, !turn.included);
    }
}

#[must_use]
pub fn cursor(manager: &Manager) -> usize {
    manager.cursor
}

#[must_use]
pub fn count(manager: &Manager) -> usize {
    manager.rows.len()
}

#[must_use]
pub fn selections(manager: &Manager) -> &Selections {
    &manager.pending
}

#[must_use]
pub fn overlay(
    manager: &Manager,
    width: usize,
    input: Option<u32>,
    window: std::num::NonZeroU32,
) -> Overlay {
    let active = manager.rows.iter().filter(|turn| turn.included).count();
    let heading = Heading::Context {
        active,
        total: manager.rows.len(),
        notice: manager.notice.replace('\n', " "),
        input,
        window,
    };
    let cards = manager
        .rows
        .iter()
        .enumerate()
        .map(|(index, turn)| Card::Turn {
            pending: manager.pending.contains_key(&turn.number),
            selected: index == manager.cursor,
            number: turn.number,
            bytes: turn.bytes,
            included: turn.included,
            text: turn.text.clone(),
        })
        .collect();
    Overlay {
        heading,
        width,
        cards,
    }
}
