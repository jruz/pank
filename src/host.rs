use crate::{
    accounts,
    capabilities::api,
    config, diagnostics,
    events::{self, Action, Bus, Command, Delivery, Notice, Offer},
    extensions, logs,
    modules::{self, Extension},
    servers::{self, Servers},
    watch::{self as files, Changes},
};
use pank_gleam::{
    Session as GleamSession,
    contracts::{
        self, Feature,
        accounts::{
            self as accounts_contract, AccountStatus, Availability as WireAvailability,
            Decision as AccountDecision, Effect as AccountEffect, Event as AccountEvent, Observed,
            Request as AccountRequest,
        },
    },
};
use serde_json::{Value, json};
use std::path;
use tokio::sync::{mpsc, oneshot};

pub type ServerUpdates =
    tokio::sync::watch::Receiver<Vec<pank_gleam::contracts::config::McpServer>>;

pub type Notices = mpsc::UnboundedReceiver<Notice>;

struct AccountsUnit {
    feature: Option<Feature<AccountRequest, AccountDecision>>,
    observed: Observed,
    source: Option<Result<String, String>>,
}

struct Host {
    accounts: AccountsUnit,
    bus: Bus,
    directory: path::PathBuf,
    handlers: Vec<crate::provider_handlers::Unit>,
    port: Option<u16>,
    servers: Servers,
    session: GleamSession,
    settings: Option<ServerUpdates>,
    waiting: Vec<(
        oneshot::Sender<Vec<Offer>>,
        std::collections::BTreeSet<String>,
    )>,
}

async fn refresh_accounts(host: &mut Host) {
    let candidate = modules::read_gleam(&host.directory, Extension::Accounts)
        .await
        .map_err(|error| error.to_string());
    if host.accounts.source.as_ref() == Some(&candidate) {
        return;
    }
    let text = match &candidate {
        Ok(text) => text.clone(),
        Err(reason) => {
            diagnostics::extension("accounts.gleam", "load", "cannot read extension");
            report(&host.bus, "accounts.gleam", reason);
            host.accounts.source = Some(candidate);
            return;
        }
    };
    let mut session = host.session.clone();
    let compiled = contracts::load(&mut session, &accounts_contract::ACCOUNTS, &text).await;
    let mut feature = match compiled {
        Ok(feature) => feature,
        Err(error) => {
            diagnostics::extension("accounts.gleam", "load", "script failed");
            let reason = error.to_string();
            report(&host.bus, "accounts.gleam", &reason);
            host.accounts.source = Some(candidate);
            return;
        }
    };
    let probe = AccountRequest {
        state: Observed::Unobserved,
        event: AccountEvent::SessionStart,
        availability: WireAvailability::Unavailable,
        can_continue: false,
    };
    if let Err(error) = contracts::request(&mut feature, probe).await {
        diagnostics::extension("accounts.gleam", "load", "script failed");
        let reason = error.to_string();
        report(&host.bus, "accounts.gleam", &reason);
        host.accounts.source = Some(candidate);
        return;
    }
    host.accounts.feature = Some(feature);
    host.accounts.source = Some(candidate);
}

async fn refresh_mcp_config(host: &mut Host) {
    servers::invalidate(&mut host.servers);
    if config::options().no_mcp {
        return;
    }
    let servers = match &mut host.settings {
        Some(updates) => updates.borrow_and_update().clone(),
        None => match extensions::load_config(&host.session).await {
            Ok(settings) => settings.mcp_servers,
            Err(error) => {
                let reason = error.to_string();
                report(&host.bus, "config.gleam", &reason);
                return;
            }
        },
    };
    match modules::read_gleam(&host.directory, Extension::Mcp).await {
        Ok(source) => servers::configure(&mut host.servers, servers, source),
        Err(error) => {
            let reason = error.to_string();
            report(&host.bus, "mcp.gleam", &reason);
        }
    }
}
fn report(bus: &Bus, name: &str, reason: &str) {
    let notice = Notice::Feedback(format!("{name}: {reason}"));
    events::notify(bus, notice);
}

async fn refresh(host: &mut Host) {
    crate::provider_handlers::refresh(&mut host.handlers, &host.directory, &host.bus).await;
    refresh_mcp_config(host).await;
    refresh_accounts(host).await;
}

fn account_event(delivery: &Delivery) -> Option<AccountEvent> {
    if delivery.name == "session_start" {
        return Some(AccountEvent::SessionStart);
    }
    if delivery.name == "turn_start" {
        return Some(AccountEvent::TurnStart);
    }
    if delivery.name != "command" {
        return None;
    }
    let command = delivery
        .payload
        .get("command")
        .and_then(Value::as_str)?
        .to_owned();
    let arguments = match delivery.payload.get("arguments").and_then(Value::as_str) {
        Some(text) => text.to_owned(),
        None => String::new(),
    };
    Some(AccountEvent::Command { command, arguments })
}

fn validate_account_decision(
    availability: &WireAvailability,
    decision: &AccountDecision,
) -> Result<Option<accounts::AccountName>, String> {
    let mut selected: Option<accounts::AccountName> = None;
    for effect in &decision.effects {
        if let AccountEffect::SelectAccount(target) = effect {
            let WireAvailability::Available { saved, .. } = availability else {
                return Err(format!("Cannot select missing account {target}"));
            };
            if !saved.iter().any(|name| name == target) {
                return Err(format!("Cannot select missing account {target}"));
            }
            let validated = accounts::name(target).map_err(|error| error.to_string())?;
            selected = Some(validated);
        }
    }
    let allowed_active = |candidate: &str| match availability {
        WireAvailability::Available { active, .. } => {
            active == candidate
                || selected
                    .as_ref()
                    .is_some_and(|chosen| accounts::as_str(chosen) == candidate)
        }
        WireAvailability::Unavailable | WireAvailability::ReadFailed(_) => false,
    };
    for effect in &decision.effects {
        if let AccountEffect::PublishAccount {
            status: AccountStatus::Active(account),
            ..
        } = effect
            && !allowed_active(account)
        {
            return Err(format!(
                "Missing account {account} cannot become an active credential"
            ));
        }
    }
    if let Observed::ActiveAccount(name) = &decision.state
        && !allowed_active(name)
    {
        return Err(format!(
            "Missing account {name} cannot become an active credential"
        ));
    }
    Ok(selected)
}

async fn deliver_accounts(host: &mut Host, delivery: &Delivery) {
    let Some(event) = account_event(delivery) else {
        return;
    };
    account_request(host, delivery, event).await;
}

async fn account_request(host: &mut Host, delivery: &Delivery, event: AccountEvent) {
    let command = matches!(event, AccountEvent::Command { .. });
    let Some(feature) = host.accounts.feature.as_mut() else {
        return;
    };
    let availability = match accounts::list() {
        Ok(accounts::Availability::Unavailable) => WireAvailability::Unavailable,
        Ok(accounts::Availability::Available { active, saved }) => WireAvailability::Available {
            active: accounts::as_str(&active).to_owned(),
            saved: saved
                .iter()
                .map(|name| accounts::as_str(name).to_owned())
                .collect(),
        },
        Err(error) => {
            let reason = error.to_string();
            WireAvailability::ReadFailed(reason)
        }
    };
    let request = AccountRequest {
        state: host.accounts.observed.clone(),
        event,
        availability: availability.clone(),
        can_continue: api::can_continue(),
    };
    let decision = match contracts::request(feature, request).await {
        Ok(decision) => decision,
        Err(error) => {
            diagnostics::extension("accounts.gleam", &delivery.name, "script failed");
            let reason = format!("{}: {error}", delivery.name);
            report(&host.bus, "accounts.gleam", &reason);
            return;
        }
    };
    let selected = match validate_account_decision(&availability, &decision) {
        Ok(selected) => selected,
        Err(reason) => {
            diagnostics::extension("accounts.gleam", &delivery.name, "invalid action");
            report(&host.bus, "accounts.gleam", &reason);
            return;
        }
    };
    if let Some(target) = selected
        && let Err(error) = accounts::select(&target)
    {
        diagnostics::extension("accounts.gleam", &delivery.name, "script failed");
        let reason = error.to_string();
        report(&host.bus, "accounts.gleam", &reason);
        return;
    }
    host.accounts.observed = decision.state;
    apply_effects(host, delivery, command, decision.effects);
}

fn apply_effects(host: &Host, delivery: &Delivery, command: bool, effects: Vec<AccountEffect>) {
    for effect in effects {
        let action = match effect {
            AccountEffect::Subscriptions(profile) => {
                if !command {
                    report(
                        &host.bus,
                        "accounts.gleam",
                        "Opening subscriptions requires a command",
                    );
                    return;
                }
                let notice = Notice::Subscriptions(profile);
                Action::Notice(notice)
            }
            AccountEffect::SelectAccount(_) => continue,
            AccountEffect::PublishAccount { provider, status } => {
                let fact = match status {
                    AccountStatus::Missing => Value::Null,
                    AccountStatus::Active(account) => {
                        json!({"provider": provider, "active": account})
                    }
                };
                let key = "account".to_owned();
                let notice = Notice::Fact(key, fact);
                Action::Notice(notice)
            }
            AccountEffect::RefreshQuotas(provider) => {
                let notice = Notice::Quotas(provider);
                Action::Notice(notice)
            }
            AccountEffect::Notify(message) => {
                let notice = Notice::Feedback(message);
                Action::Notice(notice)
            }
            AccountEffect::Submit(content) => {
                let notice = Notice::Submit(content);
                Action::Notice(notice)
            }
        };
        events::apply(delivery, action);
    }
}

async fn deliver(host: &mut Host, delivery: &Delivery) {
    crate::provider_handlers::deliver(&mut host.handlers, delivery, host.port);
    deliver_accounts(host, delivery).await;
}

fn answer_waiting(host: &mut Host) {
    if host.waiting.is_empty() || servers::connecting(&host.servers) {
        return;
    }
    for (reply, reserved) in std::mem::take(&mut host.waiting) {
        if reply.is_closed() {
            continue;
        }
        if let Err(reason) = servers::publish(&mut host.servers, &reserved) {
            report(&host.bus, "mcp.gleam", &reason);
        }
        let served = servers::offers(&host.servers).collect();
        answer(reply, served);
    }
}

fn answer<T>(reply: oneshot::Sender<T>, value: T) {
    if let Err(_abandoned) = reply.send(value) {
        tracing::debug!("Extension request abandoned");
    }
}

async fn execute(host: &mut Host, command: Command) {
    match command {
        Command::Call {
            registration,
            arguments,
            name,
            mut reply,
        } => {
            let result = serde_json::from_str(&arguments)
                .map_err(|error| format!("Invalid arguments: {error}"))
                .and_then(|parsed| {
                    servers::call(&host.servers, registration, &name, &parsed)
                        .ok_or_else(|| String::from("Tool registration replaced"))
                });
            match result {
                Ok(response) => {
                    tokio::spawn(async move {
                        tokio::select! {
                        biased;
                        () = reply.closed() => (),
                        outcome = response => answer(reply, outcome),
                        }
                    });
                }
                Err(reason) => {
                    let failure = Err(reason);
                    answer(reply, failure);
                }
            }
        }
        Command::Event(delivery) => deliver(host, &delivery).await,
        Command::Settle(reply) => {
            let settled = ();
            answer(reply, settled);
        }
        Command::Tools { reply, reserved } => host.waiting.push((reply, reserved)),
    }
}

async fn settings_changed(
    settings: &mut Option<ServerUpdates>,
) -> Result<(), tokio::sync::watch::error::RecvError> {
    match settings {
        Some(updates) => updates.changed().await,
        None => std::future::pending().await,
    }
}

async fn serve(
    mut host: Host,
    mut changes: Changes,
    mut commands: mpsc::UnboundedReceiver<Command>,

    stopped: mpsc::UnboundedSender<Notice>,
) {
    loop {
        tokio::select! {
            biased;
            () = files::changed(&mut changes) => refresh(&mut host).await,
            result = settings_changed(&mut host.settings) => match result {
                Ok(()) => refresh_mcp_config(&mut host).await,
                Err(_) => return,
            },
            () = stopped.closed() => return,
            settled=servers::settle(&mut host.servers)=>if let Err(error)=settled{let reason=error.to_string();report(&host.bus,"mcp.gleam",&reason);},
            received = commands.recv() => match received {
                Some(command) => execute(&mut host, command).await,
                None => return,
            },
        }
        answer_waiting(&mut host);
    }
}

async fn report_logs(bus: Bus) {
    if let Some(reason) = logs::failure().await {
        report(&bus, "logs", &reason);
    }
}

#[must_use]
pub fn start(
    directory: &path::Path,
    changes: &Changes,
    local_port: Option<u16>,
    session: &pank_gleam::Session,
) -> (Bus, Notices) {
    start_with_settings(directory, changes, local_port, session, None)
}

#[must_use]
pub fn start_with_settings(
    directory: &path::Path,
    changes: &Changes,
    local_port: Option<u16>,
    session: &pank_gleam::Session,
    settings: Option<ServerUpdates>,
) -> (Bus, Notices) {
    let (commands, received) = mpsc::unbounded_channel();
    let (notices, reports) = mpsc::unbounded_channel();
    let stopped = notices.clone();
    let bus = events::channel(directory, session, commands, notices);
    let mut updates = changes.clone();
    updates.mark_changed();
    let servers = Servers::default();
    let host = Host {
        handlers: Vec::new(),
        port: local_port,
        accounts: AccountsUnit {
            feature: None,
            observed: Observed::Unobserved,
            source: None,
        },
        bus: bus.clone(),
        directory: directory.to_owned(),
        servers,
        settings,
        session: session.clone(),
        waiting: Vec::new(),
    };
    let reporter = bus.clone();
    let unavailable = report_logs(reporter);
    tokio::spawn(unavailable);
    let service = serve(host, updates, received, stopped);
    tokio::spawn(service);
    (bus, reports)
}
