use crate::{
    capabilities::render::{self, Panel, Row, Start},
    completion::{bindings, prompt},
    secrets, theme,
};
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use pank_gleam::contracts::{
    editor::{Bindings, Secret as Action},
    input,
};
use ratatui::{Frame, text::Line};
use std::io;
use tokio::task::JoinHandle;

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("No API keys configured in input.gleam")]
    Empty,
    #[error(transparent)]
    Storage(#[from] secrets::Error),
    #[error("API key task interrupted")]
    Task(#[from] tokio::task::JoinError),
}

type Listing = Result<Vec<secrets::Status>, Error>;

enum State {
    Delete,
    Edit(String),
    Failed,
    List,
    Loading(JoinHandle<Listing>),
    Saving(JoinHandle<Listing>),
}

pub struct Dialog {
    changed: bool,
    entries: Vec<secrets::Status>,
    index: usize,
    notice: Option<String>,
    state: State,
}

async fn load(names: Vec<String>) -> Listing {
    if names.is_empty() {
        return Err(Error::Empty);
    }
    let rows = secrets::list(names).await?;
    Ok(rows)
}

pub fn open(view: &input::View) -> io::Result<Dialog> {
    let names = view.providers.clone();
    if names.is_empty() {
        let error = io::Error::other(Error::Empty);
        return Err(error);
    }
    let listing = load(names);
    let task = tokio::spawn(listing);
    Ok(Dialog {
        changed: false,
        entries: Vec::new(),
        index: 0,
        notice: None,
        state: State::Loading(task),
    })
}

async fn completed(task: &mut JoinHandle<Listing>) -> Listing {
    task.await?
}

pub async fn settle(dialog: &mut Option<Dialog>) {
    let Some(dialog) = dialog else {
        return std::future::pending().await;
    };
    let task = match &mut dialog.state {
        State::Loading(task) | State::Saving(task) => task,
        State::List | State::Edit(_) | State::Delete | State::Failed => {
            return std::future::pending().await;
        }
    };
    match completed(task).await {
        Ok(entries) => {
            dialog.entries = entries;
            dialog.changed = matches!(dialog.state, State::Saving(_));
            dialog.state = State::List;
        }
        Err(error) => {
            let message = error.to_string();
            dialog.notice = Some(message);
            dialog.state = State::Failed;
        }
    }
}

fn save(dialog: &mut Dialog, value: Option<String>) {
    let Some(selected) = dialog.entries.get(dialog.index) else {
        return;
    };
    let name = selected.name.clone();
    let names = dialog.entries.iter().map(|row| row.name.clone()).collect();
    let task = tokio::spawn(async move {
        secrets::update(name, value).await?;
        load(names).await
    });
    dialog.state = State::Saving(task);
}

fn warn(dialog: &mut Dialog, message: &str) {
    let notice = message.to_owned();
    dialog.notice = Some(notice);
}

fn insert(dialog: &mut Dialog, text: &str) {
    let State::Edit(draft) = &mut dialog.state else {
        return;
    };
    if !text.bytes().all(|byte| byte.is_ascii_graphic()) {
        warn(dialog, "Use a single key without spaces or line breaks.");
        return;
    }
    dialog.notice = None;
    draft.push_str(text);
}

fn select(dialog: &mut Dialog, action: Action) {
    let Some(selected) = dialog.entries.get(dialog.index) else {
        return;
    };
    match action {
        Action::Up => dialog.index = dialog.index.saturating_sub(1),
        Action::Down => dialog.index = (dialog.index + 1).min(dialog.entries.len() - 1),
        Action::Submit => {
            let draft = String::new();
            dialog.state = State::Edit(draft);
        }
        Action::Delete if selected.saved => dialog.state = State::Delete,
        Action::Delete => warn(dialog, "No key saved here to delete."),
        Action::Back | Action::Backspace | Action::Clear => {}
    }
}

fn apply(dialog: &mut Dialog, action: Action) -> bool {
    if matches!(dialog.state, State::Loading(_) | State::Saving(_)) {
        return false;
    }
    dialog.notice = None;
    dialog.changed = false;
    match (&mut dialog.state, action) {
        (State::List | State::Failed, Action::Back) => return true,
        (State::List, _) => select(dialog, action),
        (State::Edit(_) | State::Delete, Action::Back) => dialog.state = State::List,
        (State::Delete, Action::Submit) => save(dialog, None),
        (State::Edit(draft), Action::Backspace) => {
            draft.pop();
        }
        (State::Edit(draft), Action::Clear) => draft.clear(),
        (State::Edit(draft), Action::Submit) => {
            if draft.is_empty() {
                warn(dialog, "Enter an API key.");
                return false;
            }
            let value = std::mem::take(draft);
            let replacement = Some(value);
            save(dialog, replacement);
        }
        _ => {}
    }
    false
}

fn press(dialog: &mut Dialog, bindings: &Bindings, key: KeyEvent) -> bool {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    if let KeyCode::Char(ch) = key.code
        && !ctrl
    {
        if !alt {
            let text = ch.to_string();
            insert(dialog, &text);
        }
        return false;
    }
    let name = if let KeyCode::Char(ch) = key.code {
        ch.to_string()
    } else {
        format!("{:?}", key.code)
    };
    let event = bindings::secret(key, &name);
    bindings::action(&event, &bindings.secrets).is_some_and(|action| apply(dialog, action))
}

pub fn handle(dialog: &mut Dialog, bindings: &Bindings, event: Event) -> bool {
    match event {
        Event::Key(key) if key.kind != KeyEventKind::Release => {
            return press(dialog, bindings, key);
        }
        Event::Paste(text) => {
            let value = text.trim();
            insert(dialog, value);
        }
        Event::FocusGained
        | Event::FocusLost
        | Event::Key(_)
        | Event::Mouse(_)
        | Event::Resize(..) => {}
    }
    false
}

pub fn panel(dialog: &Dialog) -> io::Result<input::Panel> {
    let notice = match &dialog.notice {
        Some(value) => value.clone(),
        None => String::new(),
    };
    let fact = |(index, status): (usize, &secrets::Status)| input::Key {
        name: status.name.clone(),
        saved: status.saved,
        environment: matches!(status.source, secrets::Source::Environment),
        selected: index == dialog.index,
    };
    let selected = || {
        dialog
            .entries
            .get(dialog.index)
            .map(|status| fact((dialog.index, status)))
            .ok_or_else(|| io::Error::other("Missing selected API key"))
    };
    let state = match &dialog.state {
        State::Loading(_) => input::Panel::Loading,
        State::Saving(_) => input::Panel::Saving,
        State::Failed => input::Panel::Failed(notice),
        State::List => {
            let keys = dialog.entries.iter().enumerate().map(fact).collect();
            input::Panel::Listing(keys, notice, dialog.changed)
        }
        State::Edit(value) => {
            let size = value.len().min(24);
            let mask = "\u{2022}".repeat(size);
            let key = selected()?;
            input::Panel::Editing(key, mask, notice)
        }
        State::Delete => {
            let key = selected()?;
            input::Panel::Deleting(key, notice)
        }
    };
    Ok(state)
}
pub fn render(
    frame: &mut Frame<'_>,
    dialog: &Dialog,
    view: &input::Dialog,
    colors: &theme::Palette,
) {
    paint(
        frame,
        view,
        colors,
        if matches!(dialog.state, State::List) {
            dialog.index
        } else {
            0
        },
    );
}

pub fn paint(frame: &mut Frame<'_>, view: &input::Dialog, colors: &theme::Palette, item: usize) {
    let panel = Panel {
        help: &view.help,
        spacing: &view.spacing,
        title: &view.title,
    };
    let top = Row { item: 0, offset: 0 };

    let start = Start::Reveal { item, top };
    let count = view.cards.len();
    render::overlay(frame, &panel, count, (start, (0, 0)), |index| {
        let Some(card) = view.cards.get(index) else {
            return Vec::new();
        };
        match prompt::rows(card, colors) {
            Ok(lines) => lines,
            Err(error) => vec![Line::from(error.to_string())],
        }
    });
}
