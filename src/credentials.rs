use crate::{api_keys, capabilities::popup, subscriptions};
use crossterm::event::Event;
use pank_gleam::contracts::{editor::Bindings, input};
use std::io;

pub enum Dialog {
    Keys(api_keys::Dialog),
    Subscriptions(Box<subscriptions::Dialog>),
}

pub fn state(dialog: &Dialog) -> popup::State {
    match dialog {
        Dialog::Keys(keys) => api_keys::state(keys),
        Dialog::Subscriptions(accounts) => subscriptions::state(accounts),
    }
}

pub fn handle(dialog: &mut Dialog, bindings: &Bindings, event: Event) -> bool {
    match dialog {
        Dialog::Keys(keys) => api_keys::handle(keys, bindings, event),
        Dialog::Subscriptions(accounts) => subscriptions::handle(accounts, bindings, &event),
    }
}

pub async fn settle(dialog: &mut Option<Dialog>) {
    match dialog {
        Some(Dialog::Keys(keys)) => api_keys::settle(keys).await,
        Some(Dialog::Subscriptions(accounts)) => subscriptions::settle(accounts).await,
        None => std::future::pending().await,
    }
}

pub fn panel(dialog: &Dialog) -> io::Result<input::Panel> {
    match dialog {
        Dialog::Keys(keys) => api_keys::panel(keys),
        Dialog::Subscriptions(accounts) => {
            let view = subscriptions::panel(accounts);
            Ok(view)
        }
    }
}
