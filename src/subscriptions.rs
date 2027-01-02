use crate::{
    accounts::{self, Change, Entry},
    capabilities::popup,
    completion::bindings,
    events::{self, Bus, Notice},
    log_view, login,
};
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use pank_gleam::contracts::{
    accounts::Provider,
    editor::{Bindings, Secret as Action},
    input::{Account, Panel},
};
use tokio::task::JoinHandle;

type Listing = JoinHandle<Result<Vec<Entry>, accounts::Error>>;

enum State {
    Accounts,
    Confirm(Entry),
    Failed(String),
    Loading(Listing),
    Providers,
    Rename(Entry, String),
    Retry(String),
    Saving(Listing),
    Waiting(login::Pending),
}

pub struct Dialog {
    bus: Bus,
    index: usize,
    message: String,
    popup: popup::State,
    profile: Provider,
    rows: Vec<Entry>,
    state: State,
}

pub fn manage(profile: Provider, bus: Bus) -> Dialog {
    let listing = tokio::task::spawn_blocking(accounts::entries);
    Dialog {
        bus,
        profile,
        rows: Vec::new(),
        index: 0,
        message: String::new(),
        popup: popup::State::default(),
        state: State::Loading(listing),
    }
}

pub fn state(dialog: &Dialog) -> popup::State {
    dialog.popup
}

fn publish(dialog: &Dialog) {
    let provider = &dialog.profile.provider;
    let fact = match dialog.rows.iter().find(|row| row.active) {
        None => serde_json::Value::Null,
        Some(row) => serde_json::json!({"provider":provider,"active":row.label}),
    };
    let key = "account".to_owned();
    events::notify(&dialog.bus, Notice::Fact(key, fact));
    let name = provider.clone();
    events::notify(&dialog.bus, Notice::Quotas(name));
}

fn show_accounts(dialog: &mut Dialog) {
    dialog.index = dialog
        .rows
        .iter()
        .position(|row| row.active)
        .unwrap_or_default();
    dialog.state = if dialog.rows.is_empty() {
        State::Providers
    } else {
        State::Accounts
    };
}

async fn sign_in(pending: &mut login::Pending) -> (Option<State>, String) {
    match login::progress(pending).await {
        Ok(tokens) => {
            let task = tokio::task::spawn_blocking(move || {
                accounts::sign_in(tokens)?;
                accounts::entries()
            });
            (Some(State::Saving(task)), String::new())
        }
        Err(login::Error::Browser) => (None, login::Error::Browser.to_string()),
        Err(error) => (Some(State::Retry(error.to_string())), String::new()),
    }
}

pub async fn settle(dialog: &mut Dialog) {
    let task = match &mut dialog.state {
        State::Waiting(pending) => {
            let (next, message) = sign_in(pending).await;
            if let Some(state) = next {
                dialog.state = state;
            }
            dialog.message = message;
            return;
        }
        State::Loading(task) | State::Saving(task) => task,
        State::Providers
        | State::Accounts
        | State::Confirm(_)
        | State::Rename(..)
        | State::Retry(_)
        | State::Failed(_) => return std::future::pending().await,
    };
    let result = task.await;
    match result {
        Ok(Ok(rows)) => {
            dialog.rows = rows;
            if matches!(dialog.state, State::Saving(_)) {
                publish(dialog);
                show_accounts(dialog);
            } else {
                dialog.state = State::Providers;
            }
        }
        Ok(Err(error)) => dialog.state = State::Failed(error.to_string()),
        Err(error) => dialog.state = State::Failed(error.to_string()),
    }
}

fn change(dialog: &mut Dialog, entry: Entry, action: Change) {
    let task = tokio::task::spawn_blocking(move || {
        accounts::change(&entry, action)?;
        accounts::entries()
    });
    dialog.state = State::Saving(task);
}

fn begin(dialog: &mut Dialog) {
    dialog.state = match login::begin(&dialog.profile) {
        Ok(pending) => State::Waiting(pending),
        Err(error) => State::Retry(error.to_string()),
    };
}

fn back(dialog: &mut Dialog) -> bool {
    match dialog.state {
        State::Providers | State::Failed(_) | State::Loading(_) => return true,
        State::Saving(_) => {}
        State::Accounts => dialog.state = State::Providers,
        State::Confirm(_) | State::Rename(..) => dialog.state = State::Accounts,
        State::Waiting(_) | State::Retry(_) => show_accounts(dialog),
    }
    false
}

fn choose(dialog: &mut Dialog, action: Action) {
    let Some(row) = dialog.rows.get(dialog.index).cloned() else {
        if matches!(action, Action::Submit) {
            begin(dialog);
        }
        return;
    };
    match action {
        Action::Submit if !row.active => change(dialog, row, Change::Switch),
        Action::Delete => dialog.state = State::Confirm(row),
        Action::Rename => dialog.state = State::Rename(row, String::new()),
        Action::Submit
        | Action::Back
        | Action::Backspace
        | Action::Clear
        | Action::CopyLink
        | Action::OpenBrowser => {}
    }
}

fn edit(dialog: &mut Dialog, key: Action) {
    let State::Rename(entry, draft) = &mut dialog.state else {
        return;
    };
    match key {
        Action::Clear => draft.clear(),
        Action::Backspace => {
            draft.pop();
        }
        Action::Submit if draft.trim().is_empty() => {
            "Enter an account name.".clone_into(&mut dialog.message);
        }
        Action::Submit => {
            let selected = entry.clone();
            let value = std::mem::take(draft);
            change(dialog, selected, Change::Rename(value));
        }
        Action::Back | Action::Delete | Action::Rename | Action::CopyLink | Action::OpenBrowser => {
        }
    }
}

pub fn handle(dialog: &mut Dialog, bindings: &Bindings, input: &Event) -> bool {
    let Event::Key(key) = *input else {
        return false;
    };
    if key.kind == KeyEventKind::Release {
        return false;
    }
    dialog.message.clear();
    let name = if let KeyCode::Char(ch) = key.code {
        if let State::Rename(_, draft) = &mut dialog.state
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            if !ch.is_control() && draft.len() < 64 {
                draft.push(ch);
            }
            return false;
        }
        ch.to_string()
    } else {
        format!("{:?}", key.code)
    };
    if matches!(dialog.state, State::Accounts)
        && let Some(binding) = bindings::navigation(key, &name, bindings)
        && popup::navigate(
            &mut dialog.popup,
            &mut dialog.index,
            dialog.rows.len() + 1,
            binding,
        )
    {
        return false;
    }
    let mut event = bindings::secret(key, &name);
    event.mode = "subscriptions";
    let Some(action) = bindings::action(&event, &bindings.secrets) else {
        return false;
    };
    if matches!(action, Action::Back) {
        return back(dialog);
    }
    match (&mut dialog.state, action) {
        (State::Providers, Action::Submit) if !dialog.rows.is_empty() => show_accounts(dialog),
        (State::Providers | State::Retry(_), Action::Submit) => begin(dialog),
        (State::Failed(_), Action::Submit) => {
            dialog.state = State::Loading(tokio::task::spawn_blocking(accounts::entries));
        }
        (State::Accounts, _) => choose(dialog, action),
        (State::Confirm(row), Action::Submit) => {
            let selected = row.clone();
            change(dialog, selected, Change::Logout);
        }
        (State::Rename(..), code) => edit(dialog, code),
        (State::Waiting(pending), Action::OpenBrowser) => login::reopen(pending),
        (State::Waiting(pending), Action::CopyLink) => {
            dialog.message = match log_view::clipboard(login::address(pending)) {
                Ok(()) => "Copy requested.".to_owned(),
                Err(error) => error.to_string(),
            };
        }
        _ => {}
    }
    false
}

fn account(entry: &Entry, selected: bool) -> Account {
    Account {
        name: entry.label.clone(),
        email: entry.email.clone(),
        active: entry.active,
        selected,
    }
}

pub fn panel(dialog: &Dialog) -> Panel {
    let label = dialog.profile.label.clone();
    let message = dialog.message.clone();
    match &dialog.state {
        State::Loading(_) => Panel::ReadingAccounts,
        State::Saving(_) => Panel::UpdatingAccounts,
        State::Providers => Panel::Subscriptions(label, dialog.rows.len().to_string(), message),
        State::Accounts => {
            let rows = dialog
                .rows
                .iter()
                .enumerate()
                .map(|(index, row)| account(row, index == dialog.index))
                .collect();
            Panel::Accounts(label, rows, message)
        }
        State::Confirm(row) => Panel::Logout(label, account(row, true)),
        State::Rename(row, draft) => {
            Panel::RenameAccount(label, account(row, true), draft.clone(), message)
        }
        State::Waiting(_) => Panel::SigningIn(label, message),
        State::Retry(reason) | State::Failed(reason) => Panel::RetryLogin(label, reason.clone()),
    }
}
