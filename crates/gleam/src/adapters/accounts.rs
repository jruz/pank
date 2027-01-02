use crate::{
    boundary::{self, text, variant},
    primitives::{self, Module},
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Observed {
    Unobserved,
    NoAccount,
    ActiveAccount(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Availability {
    Unavailable,
    Available { active: String, saved: Vec<String> },
    ReadFailed(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    SessionStart,
    TurnStart,
    Command { command: String, arguments: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub state: Observed,
    pub event: Event,
    pub availability: Availability,
    pub can_continue: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccountStatus {
    Missing,
    Active(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provider {
    pub authorize: String,
    pub label: String,
    pub provider: String,
    pub redirect: String,
    pub scope: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effect {
    PublishAccount {
        provider: String,
        status: AccountStatus,
    },
    SelectAccount(String),
    RefreshQuotas(String),
    Notify(String),
    Submit(String),
    Subscriptions(Provider),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    pub state: Observed,
    pub effects: Vec<Effect>,
}

const SOURCE: &str = include_str!("../../../../extensions/src/pank/accounts.gleam");
const ENTRY: &str = "import accounts
import pank/accounts as a

pub fn handle(input: a.Input) -> a.Decision {
  accounts.handle(input)
}";

pub fn modules(source: &str) -> Vec<Module> {
    vec![
        primitives::module("pank/accounts", SOURCE),
        primitives::module("accounts", source),
        primitives::module("pank_entry", ENTRY),
    ]
}

pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::variants(
        module,
        "Observed",
        &[
            ("Unobserved", &[]),
            ("NoAccount", &[]),
            ("ActiveAccount", &["name: String"]),
        ],
    )?;
    schema::variants(
        module,
        "Availability",
        &[
            ("Unavailable", &[]),
            ("Available", &["active: String", "saved: List(String)"]),
            ("ReadFailed", &["reason: String"]),
        ],
    )?;
    schema::variants(
        module,
        "Event",
        &[
            ("SessionStart", &[]),
            ("TurnStart", &[]),
            ("Command", &["command: String", "arguments: String"]),
        ],
    )?;
    schema::variants(
        module,
        "Input",
        &[(
            "Input",
            &[
                "state: Observed",
                "event: Event",
                "availability: Availability",
                "can_continue: Bool",
            ],
        )],
    )?;
    schema::variants(
        module,
        "AccountStatus",
        &[("Missing", &[]), ("Active", &["account: String"])],
    )?;
    schema::variants(
        module,
        "Effect",
        &[
            (
                "PublishAccount",
                &["provider: String", "status: AccountStatus"],
            ),
            ("SelectAccount", &["name: String"]),
            ("RefreshQuotas", &["provider: String"]),
            ("Notify", &["message: String"]),
            ("Submit", &["text: String"]),
            (
                "Subscriptions",
                &[
                    "provider: String",
                    "label: String",
                    "authorize: String",
                    "redirect: String",
                    "scope: String",
                ],
            ),
        ],
    )?;
    schema::variants(
        module,
        "Decision",
        &[("Decision", &["state: Observed", "effects: List(Effect)"])],
    )
}

fn encode_observed(observed: &Observed) -> Value {
    match observed {
        Observed::Unobserved => variant(0, []),
        Observed::NoAccount => variant(1, []),
        Observed::ActiveAccount(name) => variant(2, [text(name)]),
    }
}

fn encode_availability(availability: &Availability) -> Value {
    match availability {
        Availability::Unavailable => variant(0, []),
        Availability::Available { active, saved } => {
            let encoded = saved.iter().map(|name| text(name));
            let names = run::list(encoded, None);
            let current = text(active);
            variant(1, [current, names])
        }
        Availability::ReadFailed(reason) => variant(2, [text(reason)]),
    }
}

fn encode_event(event: &Event) -> Value {
    match event {
        Event::SessionStart => variant(0, []),
        Event::TurnStart => variant(1, []),
        Event::Command { command, arguments } => variant(2, [text(command), text(arguments)]),
    }
}

fn record<'a>(value: &'a Value, label: &str) -> Result<(usize, &'a [Value]), String> {
    let Value::Record(r) = value else {
        return Err(format!("Expected {label}"));
    };
    Ok((r.shape.index, &r.fields))
}

fn nonempty(value: &Value, label: &str) -> Result<String, String> {
    let Value::Text(text) = value else {
        return Err(format!("Expected text for {label}"));
    };
    if text.trim().is_empty() {
        return Err(format!("Expected nonempty {label}"));
    }
    let owned = text.to_string();
    Ok(owned)
}

fn decode_observed(value: &Value) -> Result<Observed, String> {
    match record(value, "Observed")? {
        (0, []) => Ok(Observed::Unobserved),
        (1, []) => Ok(Observed::NoAccount),
        (2, [name]) => {
            let account = nonempty(name, "account name")?;
            let active = Observed::ActiveAccount(account);
            Ok(active)
        }
        _ => {
            let reason = "Invalid Observed state".into();
            Err(reason)
        }
    }
}

fn decode_status(value: &Value) -> Result<AccountStatus, String> {
    match record(value, "AccountStatus")? {
        (0, []) => Ok(AccountStatus::Missing),
        (1, [account]) => {
            let name = nonempty(account, "active account")?;
            let active = AccountStatus::Active(name);
            Ok(active)
        }
        _ => {
            let reason = "Invalid AccountStatus".into();
            Err(reason)
        }
    }
}

fn decode_effect(value: &Value) -> Result<Effect, String> {
    match record(value, "Effect")? {
        (0, [provider, status]) => {
            let provider = nonempty(provider, "provider")?;
            let status = decode_status(status)?;
            Ok(Effect::PublishAccount { provider, status })
        }
        (1, [name]) => {
            let account = nonempty(name, "account name")?;
            let select = Effect::SelectAccount(account);
            Ok(select)
        }
        (2, [provider]) => {
            let name = nonempty(provider, "provider")?;
            let refresh = Effect::RefreshQuotas(name);
            Ok(refresh)
        }
        (3, [message]) => {
            let text = nonempty(message, "notice")?;
            let notify = Effect::Notify(text);
            Ok(notify)
        }
        (4, [content]) => {
            let text = nonempty(content, "submit text")?;
            let submit = Effect::Submit(text);
            Ok(submit)
        }
        (5, [provider, label, authorize, redirect, scope]) => {
            let profile = Provider {
                provider: nonempty(provider, "provider")?,
                label: nonempty(label, "subscription label")?,
                authorize: nonempty(authorize, "authorization endpoint")?,
                redirect: nonempty(redirect, "callback")?,
                scope: nonempty(scope, "scope")?,
            };
            let effect = Effect::Subscriptions(profile);
            Ok(effect)
        }
        _ => {
            let reason = "Invalid account effect".into();
            Err(reason)
        }
    }
}

pub(super) fn handle(
    program: &run::Program,
    modules: &[Module],
    request: Request,
) -> Result<Decision, String> {
    let state = encode_observed(&request.state);
    let event = encode_event(&request.event);
    let availability = encode_availability(&request.availability);
    let input = variant(
        0,
        [
            state,
            event,
            availability,
            Value::Boolean(request.can_continue),
        ],
    );
    let reply = boundary::enter(program, modules, "handle", input)?;
    let (0, [state, Value::List(effects)]) = record(&reply, "Decision")? else {
        let reason = "Invalid Decision from accounts".into();
        return Err(reason);
    };
    let state = decode_observed(state)?;
    let effects = run::items(effects)
        .map(decode_effect)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Decision { state, effects })
}
