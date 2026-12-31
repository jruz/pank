use pank_gleam::contracts::listener::{Presentation, Preview};
use pank_gleam::contracts::scenario;
use pank_gleam::contracts::sources::Facts as CustomFacts;
use std::{collections::BTreeMap, sync::Arc};
use tokio::sync::watch;

pub(in crate::listeners) type Scenarios = Arc<BTreeMap<String, Preview>>;
pub(in crate::listeners) type Catalog = BTreeMap<String, Scenarios>;

pub type Surfaces = BTreeMap<String, Arc<scenario::Catalog>>;

pub enum Event {
    Assistant(String),
    Clear,
    Present(Presentation),
}

#[derive(Default)]
struct State {
    pending: Vec<Event>,
    selected: Option<String>,
}

#[derive(Clone)]
pub(in crate::listeners) struct Selection {
    diagnostics: watch::Sender<Option<String>>,
    receiver: watch::Receiver<State>,
    sender: watch::Sender<State>,
    surfaces: watch::Sender<Surfaces>,
}

#[derive(serde::Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Action {
    Clear,
    List,
    Show { scenario: String },
}

pub(in crate::listeners) type View<'session> = Option<(Catalog, &'session Selection)>;

pub enum Feedback {
    Changed,
    Listed(String),
}

pub(in crate::listeners) fn selection() -> Selection {
    let state = State::default();
    let (sender, receiver) = watch::channel(state);
    let surfaces = Surfaces::new();
    Selection {
        diagnostics: watch::Sender::new(None),
        receiver,
        sender,
        surfaces: watch::Sender::new(surfaces),
    }
}

pub(in crate::listeners) fn publish_diagnostics(selection: &Selection, report: String) {
    let current = Some(report);
    selection.diagnostics.send_replace(current);
}

pub(in crate::listeners) fn diagnostics(selection: &Selection) -> Option<String> {
    selection.diagnostics.borrow().clone()
}

pub(in crate::listeners) async fn changed(selection: &mut Selection) {
    if let Err(error) = selection.receiver.changed().await {
        tracing::debug!(%error);
    }
}

pub(in crate::listeners) fn tool(view: View<'_>, raw: &str) -> Result<Feedback, String> {
    let action = serde_json::from_str(raw).map_err(|error| {
        format!(
            "Invalid UI action at line {}, column {}. Expected list, show with scenario, or clear",
            error.line(),
            error.column()
        )
    })?;
    execute(view, action).map_err(|reason| {
        if reason.starts_with("Unknown UI scenario:") {
            "Unknown UI scenario. Use list to discover scenarios.".into()
        } else {
            reason
        }
    })
}

fn find<'snapshot>(
    snapshot: &'snapshot Catalog,
    key: &'snapshot str,
) -> Option<(&'snapshot str, &'snapshot Preview)> {
    let (owner, name) = key.rsplit_once('.')?;
    let preview = snapshot.get(owner)?.get(name)?;
    Some((owner, preview))
}

fn execute(view: View<'_>, action: Action) -> Result<Feedback, String> {
    let Some((snapshot, selection)) = view else {
        let reason = "UI scenarios require a listener session".into();
        return Err(reason);
    };
    match action {
        Action::List => {
            let listeners = snapshot.iter().flat_map(|(owner, entries)| {
                entries.keys().map(move |name| format!("{owner}.{name}"))
            });
            let names = {
                let surfaces = selection.surfaces.borrow();
                let scenarios = surfaces.iter().flat_map(|(owner, entries)| {
                    entries.keys().map(move |name| format!("ui.{owner}.{name}"))
                });
                let all = listeners.chain(scenarios).collect::<Vec<_>>();
                drop(surfaces);
                all
            };
            if names.is_empty() {
                let reason = "No UI scenarios available".into();
                return Err(reason);
            }
            let list = names.join("\n");
            let feedback = Feedback::Listed(list);
            return Ok(feedback);
        }
        Action::Show { scenario } => {
            if let Some((_, preview)) = find(&snapshot, &scenario) {
                selection.sender.send_modify(|state| {
                    let events = preview.rows.iter().cloned().map(Event::Present);
                    state.pending.extend(events);
                    if !preview.facts.is_empty() || preview.rows.is_empty() {
                        let selected = scenario.clone();
                        state.selected = Some(selected);
                    }
                });
            } else {
                show_surface(selection, scenario)?;
            }
        }
        Action::Clear => selection.sender.send_modify(|state| {
            state.selected = None;
            state.pending.clear();
            state.pending.push(Event::Clear);
        }),
    }
    Ok(Feedback::Changed)
}

pub(in crate::listeners) fn values(
    selection: &Selection,
    snapshot: &Catalog,
    live: &CustomFacts,
) -> CustomFacts {
    let mut values = live.clone();
    if let Some(key) = selection.receiver.borrow().selected.as_ref()
        && let Some((owner, preview)) = find(snapshot, key)
    {
        let prefix = format!("{owner}.");
        values.retain(|name, _| !name.starts_with(&prefix));
        for (name, value) in &preview.facts {
            let full = format!("{prefix}{name}");
            let fact = value.clone();
            values.insert(full, fact);
        }
    }
    values
}

fn surface<'catalog>(
    catalog: &'catalog Surfaces,
    key: &str,
) -> Option<&'catalog scenario::Preview> {
    let (owner, name) = key.strip_prefix("ui.")?.rsplit_once('.')?;
    catalog.get(owner)?.get(name)
}

fn show_surface(selection: &Selection, key: String) -> Result<(), String> {
    use pank_gleam::contracts::chat::RenderedItem;
    use scenario::Preview as Surface;
    let surfaces = selection.surfaces.borrow();
    let Some(preview) = surface(&surfaces, &key) else {
        return Err(format!(
            "Unknown UI scenario: {key}. Use list to discover scenarios."
        ));
    };
    selection.sender.send_modify(|state| match preview {
        Surface::Notice(text) => {
            let text = text.clone();
            let notice = Presentation::Notice(text);
            let event = Event::Present(notice);
            state.pending.push(event);
        }
        Surface::Conversation(lines, output) => {
            for (item, text) in output.items.iter().zip(lines) {
                let text = text.clone();
                let event = match item {
                    RenderedItem::User { .. } => {
                        let message = Presentation::Message(text);
                        Event::Present(message)
                    }
                    RenderedItem::Assistant { .. } => Event::Assistant(text),
                };
                state.pending.push(event);
            }
        }
        Surface::Activity(_)
        | Surface::Cache(_)
        | Surface::Context(_)
        | Surface::Help(_)
        | Surface::Input(..)
        | Surface::Interface(_)
        | Surface::Layout(..)
        | Surface::Log { .. }
        | Surface::Messages(_)
        | Surface::Panel(_)
        | Surface::Status(_)
        | Surface::Theme(_)
        | Surface::Tools(_) => state.selected = Some(key),
    });
    Ok(())
}

pub(in crate::listeners) fn drain(selection: &Selection) -> Vec<Event> {
    let mut pending = Vec::new();
    selection.sender.send_if_modified(|state| {
        pending = std::mem::take(&mut state.pending);
        false
    });
    pending
}

pub(in crate::listeners) fn surfaces(selection: &Selection, catalogs: Surfaces) -> Option<String> {
    let selected = selection.receiver.borrow().selected.clone();
    let active = selected.filter(|key| surface(&catalogs, key).is_some());
    selection.surfaces.send_replace(catalogs);
    active
}
