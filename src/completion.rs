use crate::{
    editor::{self, Completion},
    extensions, theme,
};
use std::io;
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
            paths.push(format!("@{relative}"));
        }
    }
    paths.sort_unstable();
    Ok(paths)
}

fn search(query: String) -> State {
    let (sender, receiver) = oneshot::channel();
    tokio::task::spawn_blocking(move || {
        let result = files(&query, &sender);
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
    prompt: &mut extensions::Renderer,
    editor: &editor::Editor,
) -> io::Result<()> {
    let (prefix, first) = editor::token(editor);
    if menu.prefix != prefix || menu.first != first {
        prefix.clone_into(&mut menu.prefix);
        menu.first = first;
        menu.state = if prefix.is_empty() {
            State::Closed
        } else {
            suggestions(prompt, prefix, first)?
        };
    }
    Ok(())
}

fn suggestions(prompt: &mut extensions::Renderer, prefix: &str, first: bool) -> io::Result<State> {
    let initial = first.to_string();
    let source = extensions::completion_source(prompt, &[prefix, &initial])?;
    let state = if source == "files" {
        let query = prefix.chars().skip(1).collect();
        search(query)
    } else {
        let choices = source
            .lines()
            .filter(|item| item.starts_with(prefix))
            .map(str::to_owned)
            .collect();
        matches(choices)
    };
    Ok(state)
}

pub fn key(
    menu: &mut Menu,
    bindings: &mut extensions::Renderer,
    args: &[&str],
    editor: &mut editor::Editor,
) -> io::Result<bool> {
    if matches!(menu.state, State::Closed) {
        return Ok(false);
    }
    let Some(action) = extensions::completion_action(bindings, args)? else {
        return Ok(false);
    };
    let State::Open { choices, selected } = &mut menu.state else {
        if matches!(action, Completion::Dismiss) {
            menu.state = State::Closed;
        }
        return Ok(true);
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
        Completion::Accept => {
            if let Some(value) = choices.get(*selected) {
                editor::complete(editor, value);
                let (prefix, first) = editor::token(editor);
                prefix.clone_into(&mut menu.prefix);
                menu.first = first;
            }
            menu.state = State::Closed;
        }
        Completion::Dismiss => menu.state = State::Closed,
    }
    Ok(true)
}

pub fn render(
    menu: &Menu,
    prompt: &mut extensions::Renderer,
    colors: &theme::Palette,
    width: usize,
) -> io::Result<Vec<ratatui::text::Line<'static>>> {
    match &menu.state {
        State::Closed => {
            let lines = Vec::new();
            Ok(lines)
        }
        State::Searching(_) => extensions::completion_menu(prompt, &[], "", colors, width),
        State::Failed(error) => extensions::completion_menu(prompt, &[], error, colors, width),
        State::Open { choices, selected } => {
            let start = selected.saturating_sub(4);
            let visible = choices
                .iter()
                .skip(start)
                .take(6)
                .cloned()
                .collect::<Vec<_>>();
            let choice = choices
                .get(*selected)
                .ok_or_else(|| io::Error::other("Missing active completion"))?;
            extensions::completion_menu(prompt, &visible, choice, colors, width)
        }
    }
}
