use pank_gleam::contracts::listener::{Presentation, Preview};
use pank_gleam::contracts::sources::Facts as CustomFacts;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use tokio::sync::watch;

pub(in crate::listeners) type Scenarios = Arc<BTreeMap<String, Preview>>;
pub(in crate::listeners) type Catalog = BTreeMap<String, Scenarios>;

#[derive(Clone)]
pub(in crate::listeners) struct Selection {
    receiver: watch::Receiver<Option<String>>,
    sender: watch::Sender<Option<String>>,
    surfaces: watch::Sender<BTreeSet<String>>,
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
    let (sender, receiver) = watch::channel(None);
    Selection {
        receiver,
        sender,
        surfaces: watch::Sender::new(BTreeSet::new()),
    }
}

pub(in crate::listeners) async fn changed(selection: &mut Selection) {
    if let Err(error) = selection.receiver.changed().await {
        tracing::debug!(%error);
    }
}

pub(in crate::listeners) fn tool(view: View<'_>, raw: &str) -> Result<Feedback, String> {
    let action = serde_json::from_str(raw).map_err(|error| error.to_string())?;
    execute(view, action)
}

pub(in crate::listeners) fn command(view: View<'_>, arguments: &str) -> Result<Feedback, String> {
    let words = arguments.split_whitespace().collect::<Vec<_>>();
    let action = match words.as_slice() {
        [] | ["list"] => Action::List,
        ["show", name] => Action::Show {
            scenario: (*name).to_owned(),
        },
        ["clear"] => Action::Clear,
        _ => {
            let reason = "Expected list, show <scenario> or clear".into();
            return Err(reason);
        }
    };
    execute(view, action)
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
    let selected = match action {
        Action::List => {
            let names = snapshot
                .iter()
                .flat_map(|(owner, entries)| {
                    entries.keys().map(move |name| format!("{owner}.{name}"))
                })
                .chain(selection.surfaces.borrow().iter().cloned())
                .collect::<Vec<_>>();
            if names.is_empty() {
                let reason = "No UI scenarios available".into();
                return Err(reason);
            }
            let list = names.join("\n");
            let feedback = Feedback::Listed(list);
            return Ok(feedback);
        }
        Action::Show { scenario } => {
            if find(&snapshot, &scenario).is_none()
                && !selection.surfaces.borrow().contains(&scenario)
            {
                return Err(format!(
                    "Unknown UI scenario: {scenario}. Use list to discover scenarios."
                ));
            }
            Some(scenario)
        }
        Action::Clear => None,
    };
    selection.sender.send_replace(selected);
    Ok(Feedback::Changed)
}

pub(in crate::listeners) fn values(
    selection: &Selection,
    snapshot: &Catalog,
    live: &CustomFacts,
) -> CustomFacts {
    let mut values = live.clone();
    if let Some(key) = selection.receiver.borrow().as_ref()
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

pub(in crate::listeners) fn rows(view: View<'_>) -> Vec<Presentation> {
    let mut rows = Vec::new();
    let Some((snapshot, selection)) = view else {
        return rows;
    };
    let selected = selection.receiver.borrow().clone();
    if let Some(key) = selected.as_ref()
        && let Some((_, preview)) = find(&snapshot, key)
    {
        let title = format!("Preview · {key}");
        let notice = Presentation::Notice(title);
        rows.push(notice);
        rows.extend_from_slice(&preview.rows);
    }
    rows
}

pub(in crate::listeners) fn surfaces(
    selection: &Selection,
    names: BTreeSet<String>,
) -> Option<String> {
    selection.surfaces.send_if_modified(|current| {
        if *current == names {
            return false;
        }
        *current = names;
        true
    });
    let key = selection.receiver.borrow().clone()?;
    selection.surfaces.borrow().contains(&key).then_some(key)
}
