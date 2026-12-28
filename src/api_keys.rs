use crate::{
    capabilities::render::{self, Panel, Row, Start},
    extensions::{self, Renderer},
    secrets, theme,
};
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{Frame, text::Line};
use std::io;
use tokio::task::JoinHandle;

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("No API keys configured in input.scm")]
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

#[derive(Clone, Copy, clap::ValueEnum)]
enum Action {
    Back,
    Backspace,
    Clear,
    Delete,
    Down,
    Ignore,
    Submit,
    Up,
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

pub fn open(renderer: &mut Renderer) -> io::Result<Dialog> {
    let names = extensions::api_key_names(renderer)?;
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
        Action::Back | Action::Backspace | Action::Clear | Action::Ignore => {}
    }
}

fn apply(dialog: &mut Dialog, action: Action) -> bool {
    if matches!(dialog.state, State::Loading(_) | State::Saving(_))
        || matches!(action, Action::Ignore)
    {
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

fn press(dialog: &mut Dialog, bindings: &mut Renderer, key: KeyEvent) -> bool {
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
    let args = [
        &name,
        &ctrl.to_string(),
        &alt.to_string(),
        "false",
        "api-keys",
        "idle",
        "",
        "false",
        "false",
    ];
    let action = extensions::text(bindings, &args);
    match clap::ValueEnum::from_str(&action, false) {
        Ok(binding) => apply(dialog, binding),
        Err(error) => {
            dialog.notice = Some(error);
            false
        }
    }
}

pub fn handle(dialog: &mut Dialog, bindings: &mut Renderer, event: Event) -> bool {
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

const fn mode(state: &State) -> &'static str {
    match state {
        State::Loading(_) => "loading",
        State::List => "list",
        State::Delete => "delete",
        State::Edit(_) => "edit",
        State::Saving(_) => "saving",
        State::Failed => "failed",
    }
}

fn row(dialog: &Dialog, index: usize) -> serde_json::Value {
    let key = dialog.entries.get(index);
    let mask = if let State::Edit(value) = &dialog.state {
        let count = value.len().min(24);
        "\u{2022}".repeat(count)
    } else {
        String::new()
    };
    serde_json::json!({
        "name": key.map(|entry| &entry.name),
        "source": key.map(|entry| &entry.source),
        "saved": key.is_some_and(|entry| entry.saved),
        "mode": mode(&dialog.state),
        "mask": mask,
        "selected": index == dialog.index,
        "notice": dialog.notice,
        "changed": dialog.changed,
    })
}

pub fn render(
    frame: &mut Frame<'_>,
    dialog: &Dialog,
    renderer: &mut Renderer,
    colors: &theme::Palette,
) {
    let state = mode(&dialog.state);
    let layout = match extensions::api_key_panel(renderer, state) {
        Ok(layout) => layout,
        Err(error) => {
            let message = error.to_string();
            let line = Line::from(message);
            return render::rows(frame, vec![line]);
        }
    };
    let fields = layout.lines().collect::<Vec<_>>();
    let [title, help, spacing] = fields.as_slice() else {
        let message = "input.scm: expected API key title, help and spacing";
        let line = Line::from(message);
        return render::rows(frame, vec![line]);
    };
    let panel = Panel {
        help,
        spacing,
        title,
    };
    let listing = matches!(dialog.state, State::List);
    let count = if listing { dialog.entries.len() } else { 1 };
    let top = Row { item: 0, offset: 0 };
    let item = if listing { dialog.index } else { 0 };
    let start = Start::Reveal { item, top };
    let width = usize::from(frame.area().width).saturating_sub(6);
    render::overlay(frame, &panel, count, (start, (0, 0)), |position| {
        let index = if listing { position } else { dialog.index };
        let data = row(dialog, index);
        match extensions::api_key_card(renderer, &data, colors, width) {
            Ok(lines) => lines,
            Err(error) => vec![Line::from(error.to_string())],
        }
    });
}
