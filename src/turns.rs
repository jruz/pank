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

#[derive(serde::Serialize)]
pub struct Row<'manager> {
    pending: bool,
    selected: bool,
    #[serde(flatten)]
    turn: &'manager Turn,
    width: usize,
}

pub struct Summary {
    pub active: String,
    pub notice: String,
    pub total: String,
}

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
pub fn summary(manager: &Manager) -> Summary {
    let active = manager.rows.iter().filter(|turn| turn.included).count();
    Summary {
        active: active.to_string(),
        notice: manager.notice.clone(),
        total: manager.rows.len().to_string(),
    }
}

#[must_use]
pub fn row(manager: &Manager, index: usize, width: usize) -> Option<Row<'_>> {
    let turn = manager.rows.get(index)?;
    let row = Row {
        pending: manager.pending.contains_key(&turn.number),
        selected: index == manager.cursor,
        turn,
        width,
    };
    Some(row)
}
