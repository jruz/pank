use crate::editor::{self, Completion};
use pank_gleam::contracts::{commands, input};
use std::sync::Arc;
use tokio::sync::oneshot;

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error(transparent)]
    Lookup(#[from] oneshot::error::RecvError),
    #[error(transparent)]
    Walk(#[from] ignore::Error),
}

#[derive(Default)]
pub struct Menu {
    first: bool,
    prefix: String,
    registry: Option<Arc<commands::Active>>,
    state: State,
}

#[derive(Default)]
enum State {
    #[default]
    Closed,
    Failed(String),
    Open {
        choices: Vec<String>,
        selected: usize,
    },
    Searching(oneshot::Receiver<Result<Vec<String>, Error>>),
}

fn matches(choices: Vec<String>) -> State {
    if choices.is_empty() {
        return State::Closed;
    }
    State::Open {
        choices,
        selected: 0,
    }
}

fn files(
    marker: &str,
    query: &str,
    sender: &oneshot::Sender<Result<Vec<String>, Error>>,
) -> Result<Vec<String>, Error> {
    let mut paths = Vec::new();
    let walk = ignore::WalkBuilder::new(".")
        .hidden(false)
        .ignore(false)
        .require_git(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build();
    for result in walk {
        if sender.is_closed() {
            break;
        }
        let entry = result?;
        if entry.file_type().is_some_and(|kind| kind.is_dir()) {
            continue;
        }
        let Some(path) = entry.path().to_str() else {
            continue;
        };
        let relative = path.trim_start_matches("./");
        if relative.contains(query) && !relative.contains(char::is_control) {
            paths.push(format!("{marker}{relative}"));
        }
    }
    paths.sort_unstable();
    Ok(paths)
}

fn search(marker: String, query: String) -> State {
    let (sender, receiver) = oneshot::channel();
    tokio::task::spawn_blocking(move || {
        let result = files(&marker, &query, &sender);
        let delivery = sender.send(result);
        drop(delivery);
    });
    State::Searching(receiver)
}

pub async fn changed(menu: &mut Menu) {
    let State::Searching(receiver) = &mut menu.state else {
        return std::future::pending().await;
    };
    let result = receiver
        .await
        .map_err(Error::Lookup)
        .and_then(std::convert::identity);
    menu.state = match result {
        Ok(paths) => matches(paths),
        Err(error) => {
            let message = error.to_string();
            State::Failed(message)
        }
    };
}

pub fn update(
    menu: &mut Menu,
    file_marker: &str,
    active: Option<&Arc<commands::Active>>,
    editor: &editor::Editor,
) {
    let (prefix, first) = editor::token(editor);
    if file_marker.is_empty() {
        return;
    }
    let same_registry = match (&menu.registry, active) {
        (Some(current), Some(next)) => Arc::ptr_eq(current, next),
        (None, None) => true,
        _ => false,
    };
    if menu.prefix == prefix && menu.first == first && same_registry {
        return;
    }
    prefix.clone_into(&mut menu.prefix);
    menu.first = first;
    menu.registry = active.cloned();
    menu.state = if let Some(query) = prefix.strip_prefix(file_marker) {
        let marker = file_marker.to_owned();
        let query = query.to_owned();
        search(marker, query)
    } else if first
        && !prefix.is_empty()
        && let Some(active) = active
    {
        let registry = commands::active_registry(active);
        let exact = commands::entries(registry).iter().any(|entry| {
            let name = commands::entry_name(entry);
            commands::slash_str(name) == prefix
        });
        if exact {
            State::Closed
        } else {
            let choices = commands::entries(registry)
                .iter()
                .filter(|entry| {
                    let name = commands::entry_name(entry);
                    commands::slash_str(name).starts_with(prefix)
                })
                .map(|entry| {
                    let name = commands::entry_name(entry);
                    commands::slash_str(name).to_owned()
                })
                .collect();
            matches(choices)
        }
    } else {
        State::Closed
    };
}

fn argument_free(menu: &Menu, draft: &str) -> bool {
    let Some(active) = &menu.registry else {
        return false;
    };
    let registry = commands::active_registry(active);
    commands::entries(registry).iter().any(|entry| {
        let name = commands::entry_name(entry);
        commands::slash_str(name) == draft
            && commands::entry_arguments(entry) == commands::Arguments::None
    })
}

pub fn key(menu: &mut Menu, action: Option<Completion>, editor: &mut editor::Editor) -> bool {
    if matches!(menu.state, State::Closed) {
        return false;
    }
    let Some(action) = action else { return false };
    let State::Open { choices, selected } = &mut menu.state else {
        if matches!(action, Completion::Dismiss) {
            menu.state = State::Closed;
        }
        return true;
    };
    let count = choices.len();
    match action {
        Completion::Previous => {
            *selected = if *selected == 0 {
                count - 1
            } else {
                *selected - 1
            }
        }
        Completion::Next => {
            *selected = if *selected + 1 == count {
                0
            } else {
                *selected + 1
            }
        }
        Completion::Accept | Completion::Complete => {
            if let Some(value) = choices.get(*selected) {
                editor::complete(editor, value);
                let (prefix, first) = editor::token(editor);
                prefix.clone_into(&mut menu.prefix);
                menu.first = first;
            }
            menu.state = State::Closed;
            let draft = editor::draft(editor);
            if action == Completion::Accept && argument_free(menu, draft) {
                return false;
            }
        }
        Completion::Dismiss => menu.state = State::Closed,
    }
    true
}

pub fn visible(menu: &Menu) -> input::Menu {
    match &menu.state {
        State::Closed => input::Menu::Hidden,
        State::Searching(_) => input::Menu::Finding,
        State::Failed(error) => {
            let reason = error.clone();
            input::Menu::Problem(reason)
        }
        State::Open { choices, selected } => {
            let start = selected.saturating_sub(4);
            let items = choices
                .iter()
                .enumerate()
                .skip(start)
                .take(6)
                .map(|(index, label)| input::Choice {
                    label: label.clone(),
                    hint: String::new(),
                    selected: index == *selected,
                })
                .collect();
            input::Menu::Suggestions(items)
        }
    }
}
