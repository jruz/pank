use super::{
    Contract, Request as ContractRequest,
    editor::{self, Binding, list, parts},
};
use crate::{
    Module,
    boundary::{self, optional, text, variant},
    host,
    run::{self, Value},
    schema, worker,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    marker::PhantomData,
    num::NonZeroU16,
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CommandId(String);

pub fn id_str(id: &CommandId) -> &str {
    &id.0
}

pub fn command_id(raw: &str) -> Result<CommandId, String> {
    if raw.is_empty()
        || raw.starts_with('/')
        || raw.chars().any(|ch| ch.is_whitespace() || ch.is_control())
    {
        let reason = format!("commands.gleam: invalid command id '{raw}'");
        return Err(reason);
    }
    let value = raw.to_owned();
    let id = CommandId(value);
    Ok(id)
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SlashName(String);

pub fn slash_str(name: &SlashName) -> &str {
    &name.0
}

pub fn slash_name(raw: &str) -> Result<SlashName, String> {
    if !raw.starts_with('/')
        || raw.len() <= 1
        || raw.chars().any(|ch| ch.is_whitespace() || ch.is_control())
    {
        let reason = format!("commands.gleam: invalid command name '{raw}'");
        return Err(reason);
    }
    let value = raw.to_owned();
    let name = SlashName(value);
    Ok(name)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Arguments {
    None,
    Optional,
    Required,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Target {
    ApiKeys,
    Cache,
    Context,
    Continue,
    Editor(Binding),
    Extension,
    Help,
    Instructions,
    Job,
    Jobs,
    Log,
    Model(String),
    New,
    Notice,
    PeerNotice,
    Omit,
    Palette,
    Preview,
    Reference,
    ReferenceCurrent,
    Reload,
    Restore,
    Resume,
    Sessions,
    StopJob,
    Subagents,
    Usage,
    Workflow,
    Alias(CommandId),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ResolvedTarget {
    ApiKeys,
    Cache,
    Context,
    Continue,
    Editor(Binding),
    Extension,
    Help,
    Instructions,
    Job,
    Jobs,
    Log,
    Model(String),
    New,
    Notice,
    PeerNotice,
    Omit,
    Palette,
    Preview,
    Reference,
    ReferenceCurrent,
    Reload,
    Restore,
    Resume,
    Sessions,
    StopJob,
    Subagents,
    Usage,
    Workflow,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    id: CommandId,
    name: SlashName,
    title: String,
    shortcut: String,
    help: String,
    group: String,
    usage: String,
    arguments: Arguments,
    target: Target,
}

pub fn entry_id(entry: &Entry) -> &CommandId {
    &entry.id
}

pub fn entry_name(entry: &Entry) -> &SlashName {
    &entry.name
}

pub fn entry_title(entry: &Entry) -> &str {
    &entry.title
}

pub fn entry_shortcut(entry: &Entry) -> &str {
    &entry.shortcut
}

pub fn entry_help(entry: &Entry) -> &str {
    &entry.help
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Registry {
    entries: Vec<Entry>,
    by_id: BTreeMap<CommandId, usize>,
    by_name: BTreeMap<SlashName, usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Active {
    registry: Registry,
    source: String,
}

pub fn active_registry(active: &Active) -> &Registry {
    &active.registry
}

pub fn active_source(active: &Active) -> &str {
    &active.source
}

#[derive(Clone, Debug, PartialEq)]
pub struct Invocation {
    id: CommandId,
    name: SlashName,
    target: ResolvedTarget,
    args: String,
}

pub fn invocation_id(invocation: &Invocation) -> &CommandId {
    &invocation.id
}

pub fn invocation_slash(invocation: &Invocation) -> &str {
    slash_str(&invocation.name)
}

pub fn invocation_target(invocation: &Invocation) -> &ResolvedTarget {
    &invocation.target
}

pub fn invocation_args(invocation: &Invocation) -> &str {
    &invocation.args
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Rejection {
    #[error("Unknown command: {0}")]
    UnknownCommand(String),
    #[error("Unknown command id: {0}")]
    UnknownId(String),
    #[error("{0} does not accept arguments")]
    UnexpectedArguments(String),
    #[error("{0} requires arguments")]
    MissingArguments(String),
    #[error("{0}")]
    Policy(String),
}

fn resolved_target(target: &Target) -> Option<ResolvedTarget> {
    let resolved = match target {
        Target::ApiKeys => ResolvedTarget::ApiKeys,
        Target::Cache => ResolvedTarget::Cache,
        Target::Context => ResolvedTarget::Context,
        Target::Continue => ResolvedTarget::Continue,
        Target::Editor(binding) => ResolvedTarget::Editor(*binding),
        Target::Extension => ResolvedTarget::Extension,
        Target::Help => ResolvedTarget::Help,
        Target::Instructions => ResolvedTarget::Instructions,
        Target::Job => ResolvedTarget::Job,
        Target::Jobs => ResolvedTarget::Jobs,
        Target::Log => ResolvedTarget::Log,
        Target::Model(action) => {
            let name = action.clone();
            ResolvedTarget::Model(name)
        }
        Target::New => ResolvedTarget::New,
        Target::PeerNotice => ResolvedTarget::PeerNotice,
        Target::Notice => ResolvedTarget::Notice,
        Target::Omit => ResolvedTarget::Omit,
        Target::Palette => ResolvedTarget::Palette,
        Target::Preview => ResolvedTarget::Preview,
        Target::Reference => ResolvedTarget::Reference,
        Target::ReferenceCurrent => ResolvedTarget::ReferenceCurrent,
        Target::Reload => ResolvedTarget::Reload,
        Target::Restore => ResolvedTarget::Restore,
        Target::Resume => ResolvedTarget::Resume,
        Target::Sessions => ResolvedTarget::Sessions,
        Target::StopJob => ResolvedTarget::StopJob,
        Target::Subagents => ResolvedTarget::Subagents,
        Target::Usage => ResolvedTarget::Usage,
        Target::Workflow => ResolvedTarget::Workflow,
        Target::Alias(_) => return None,
    };
    Some(resolved)
}

fn resolve_entry<'registry>(
    entries: &'registry [Entry],
    by_id: &BTreeMap<CommandId, usize>,
    mut current: &'registry Entry,
) -> Result<(&'registry Entry, ResolvedTarget), String> {
    let mut visited = BTreeSet::new();
    loop {
        let next_key = current.id.clone();
        if !visited.insert(next_key) {
            let id = id_str(&current.id);
            let reason = format!("commands.gleam: alias cycle involving '{id}'");
            return Err(reason);
        }
        if let Some(target) = resolved_target(&current.target) {
            return Ok((current, target));
        }
        let Target::Alias(next_id) = &current.target else {
            let reason = "commands.gleam: unresolved alias".to_owned();
            return Err(reason);
        };
        let Some(&index) = by_id.get(next_id) else {
            let id = id_str(next_id);
            let reason = format!("commands.gleam: unknown alias target '{id}'");
            return Err(reason);
        };
        current = &entries[index];
    }
}

fn validate_alias(
    entries: &[Entry],
    by_id: &BTreeMap<CommandId, usize>,
    entry: &Entry,
) -> Result<(), String> {
    let (canonical, _) = resolve_entry(entries, by_id, entry)?;
    if entry.arguments != canonical.arguments {
        let alias = slash_str(&entry.name);
        let command = slash_str(&canonical.name);
        let reason =
            format!("commands.gleam: alias {alias} must accept the same arguments as {command}");
        return Err(reason);
    }
    Ok(())
}

pub fn build_registry(entries: Vec<Entry>) -> Result<Registry, String> {
    let mut by_id = BTreeMap::new();
    let mut by_name = BTreeMap::new();
    for (index, item) in entries.iter().enumerate() {
        let id_key = item.id.clone();
        if by_id.insert(id_key, index).is_some() {
            let id = id_str(&item.id);
            let reason = format!("commands.gleam: duplicate command id '{id}'");
            return Err(reason);
        }
        let name_key = item.name.clone();
        if by_name.insert(name_key, index).is_some() {
            let name = slash_str(&item.name);
            let reason = format!("commands.gleam: duplicate command name '{name}'");
            return Err(reason);
        }
    }
    for item in &entries {
        validate_alias(&entries, &by_id, item)?;
    }
    let registry = Registry {
        entries,
        by_id,
        by_name,
    };
    Ok(registry)
}

pub fn entries(registry: &Registry) -> &[Entry] {
    &registry.entries
}

fn build_invocation(
    registry: &Registry,
    entry: &Entry,
    args: &str,
) -> Result<Invocation, Rejection> {
    let trimmed = args.trim();
    let display_name = slash_str(&entry.name).to_owned();
    let (canonical, target) =
        resolve_entry(&registry.entries, &registry.by_id, entry).map_err(Rejection::Policy)?;
    match canonical.arguments {
        Arguments::None if !trimmed.is_empty() => {
            let rejection = Rejection::UnexpectedArguments(display_name);
            return Err(rejection);
        }
        Arguments::Required if trimmed.is_empty() => {
            let rejection = Rejection::MissingArguments(display_name);
            return Err(rejection);
        }
        Arguments::None | Arguments::Optional | Arguments::Required => {}
    }
    let invocation = Invocation {
        id: canonical.id.clone(),
        name: canonical.name.clone(),
        target,
        args: trimmed.to_owned(),
    };
    Ok(invocation)
}

pub fn invoke_id(registry: &Registry, id: &CommandId, args: &str) -> Result<Invocation, Rejection> {
    let Some(&index) = registry.by_id.get(id) else {
        let missing = id_str(id).to_owned();
        let rejection = Rejection::UnknownId(missing);
        return Err(rejection);
    };
    let Some(entry) = registry.entries.get(index) else {
        let missing = id_str(id).to_owned();
        let rejection = Rejection::UnknownId(missing);
        return Err(rejection);
    };
    build_invocation(registry, entry, args)
}

pub fn invoke_slash(
    registry: &Registry,
    raw_name: &str,
    args: &str,
) -> Result<Invocation, Rejection> {
    let Ok(name) = slash_name(raw_name) else {
        let unknown = raw_name.to_owned();
        let rejection = Rejection::UnknownCommand(unknown);
        return Err(rejection);
    };
    let Some(&index) = registry.by_name.get(&name) else {
        let unknown = raw_name.to_owned();
        let rejection = Rejection::UnknownCommand(unknown);
        return Err(rejection);
    };
    let Some(entry) = registry.entries.get(index) else {
        let unknown = raw_name.to_owned();
        let rejection = Rejection::UnknownCommand(unknown);
        return Err(rejection);
    };
    build_invocation(registry, entry, args)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum InputDecision {
    Send(String),
    Invoke { id: CommandId, args: String },
    Notice(String),
    Reject(String),
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Setting {
    pub value: String,
    pub source: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Peer {
    Online {
        id: String,
        status: String,
        project_path: String,
    },
    Unreachable {
        id: String,
        error: String,
    },
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Messenger {
    pub session: String,
    pub directory: String,
    pub unread: String,
    pub received: String,
    pub sent: String,
    pub acknowledged: String,
    pub peers: Vec<Peer>,
    pub recent: Vec<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Watch {
    pub label: String,
    pub state: String,
    pub checked: Option<i64>,
    pub pipelines: Vec<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentEvent {
    pub time: i64,
    pub text: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Woodpecker {
    pub watches: Vec<Watch>,
    pub recent: Vec<RecentEvent>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub provider: String,
    pub name: String,
    pub effort: String,
    pub effort_source: Option<String>,
    pub reasoning_summary: Option<Setting>,
    pub verbosity: Option<Setting>,
    pub service_tier: Option<Setting>,
    pub context: Option<String>,
    pub maximum: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Context {
    pub session_id: String,
    pub now: i64,
    pub model: ModelInfo,
    pub messenger: Option<Messenger>,
    pub woodpecker: Option<Woodpecker>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Subagent {
    pub id: String,
    pub role: String,
    pub message: String,
    pub state: String,
    pub session: Option<String>,
    pub cwd: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecuteRequest {
    pub id: CommandId,
    pub args: String,
    pub context: Context,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct HelpShortcut {
    pub key: String,
    pub description: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct HelpSection {
    pub title: String,
    pub shortcuts: Vec<HelpShortcut>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct HelpView {
    pub title: String,
    pub help: String,
    pub empty: String,
    pub spacing: String,
    pub key_column: NonZeroU16,
    pub sections: Vec<HelpSection>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct PreviewActive {
    source: String,
}

pub fn preview_source(active: &PreviewActive) -> &str {
    &active.source
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum PreviewResult {
    Card(String),
    Unknown,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum Request {
    Registry,
    Transform(String),
    Execute(Box<ExecuteRequest>),
    Subagents(Vec<Subagent>),
    Help,
    PreviewLoad,
    PreviewRender(String),
}

const COMMANDS_SOURCE: &str = include_str!("../../../../extensions/src/pank/commands.gleam");
const HELP_SOURCE: &str = include_str!("../../../../extensions/src/pank/help.gleam");
const PREVIEW_SOURCE: &str = include_str!("../../../../extensions/src/pank/preview.gleam");

const COMMANDS_ENTRY: &str = "import pank/commands as c
import commands
pub fn registry(_: Nil) -> List(c.Command) { commands.registry() }
pub fn transform(draft: String) -> c.InputDecision { commands.transform(draft) }
pub fn execute(input: #(String, String, c.Environment)) -> String {
  let #(id, args, ctx) = input
  commands.execute(id, args, ctx)
}
pub fn subagent_report(agents: List(c.Subagent)) -> String { commands.subagent_report(agents) }";

const HELP_ENTRY: &str = "import pank/help as h
import help
pub fn render(_: Nil) -> h.View { help.render() }";

const PREVIEW_ENTRY: &str = "import pank/preview as p
import preview
pub fn render(state: String) -> p.Preview { preview.render(state) }";

fn command_modules(source: &str) -> Vec<Module> {
    vec![
        host::module("pank/editor", editor::SOURCE),
        host::module("pank/commands", COMMANDS_SOURCE),
        host::module("commands", source),
        host::module("pank_entry", COMMANDS_ENTRY),
    ]
}

fn help_modules(source: &str) -> Vec<Module> {
    vec![
        host::module("pank/help", HELP_SOURCE),
        host::module("help", source),
        host::module("pank_entry", HELP_ENTRY),
    ]
}

fn preview_modules(source: &str) -> Vec<Module> {
    vec![
        host::module("pank/preview", PREVIEW_SOURCE),
        host::module("preview", source),
        host::module("pank_entry", PREVIEW_ENTRY),
    ]
}

fn wrap(request: Request) -> ContractRequest {
    let boxed = Box::new(request);
    ContractRequest::Commands(boxed)
}

pub const REGISTRY: Contract<(), Option<Arc<Active>>> = Contract {
    modules: command_modules,
    request: |()| wrap(Request::Registry),
    reply: PhantomData,
};

pub const TRANSFORM: Contract<String, InputDecision> = Contract {
    modules: command_modules,
    request: |draft| {
        let req = Request::Transform(draft);
        wrap(req)
    },
    reply: PhantomData,
};

pub const EXECUTE: Contract<ExecuteRequest, String> = Contract {
    modules: command_modules,
    request: |req| {
        let boxed = Box::new(req);
        let call = Request::Execute(boxed);
        wrap(call)
    },
    reply: PhantomData,
};

pub const SUBAGENTS: Contract<Vec<Subagent>, String> = Contract {
    modules: command_modules,
    request: |agents| {
        let call = Request::Subagents(agents);
        wrap(call)
    },
    reply: PhantomData,
};

pub const HELP: Contract<(), Option<Arc<HelpView>>> = Contract {
    modules: help_modules,
    request: |()| wrap(Request::Help),
    reply: PhantomData,
};

pub const PREVIEW_LOAD: Contract<(), Option<Arc<PreviewActive>>> = Contract {
    modules: preview_modules,
    request: |()| wrap(Request::PreviewLoad),
    reply: PhantomData,
};

pub const PREVIEW_RENDER: Contract<String, PreviewResult> = Contract {
    modules: preview_modules,
    request: |state| {
        let call = Request::PreviewRender(state);
        wrap(call)
    },
    reply: PhantomData,
};

pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::variants(module, "Optional", &[("Absent", &[]), ("Present", &["a"])])?;
    schema::variants(
        module,
        "Arguments",
        &[
            ("NoArgs", &[]),
            ("OptionalArgs", &[]),
            ("RequiredArgs", &[]),
        ],
    )?;
    schema::variants(
        module,
        "Target",
        &[
            ("ApiKeys", &[]),
            ("Cache", &[]),
            ("Context", &[]),
            ("Continue", &[]),
            ("Editor", &["pank/editor.Binding"]),
            ("Extension", &[]),
            ("Help", &[]),
            ("Instructions", &[]),
            ("Job", &[]),
            ("Jobs", &[]),
            ("Log", &[]),
            ("Model", &["String"]),
            ("New", &[]),
            ("Notice", &[]),
            ("Omit", &[]),
            ("Palette", &[]),
            ("Preview", &[]),
            ("Reference", &[]),
            ("ReferenceCurrent", &[]),
            ("Reload", &[]),
            ("Restore", &[]),
            ("Resume", &[]),
            ("Sessions", &[]),
            ("StopJob", &[]),
            ("Subagents", &[]),
            ("Usage", &[]),
            ("Workflow", &[]),
            ("Alias", &["String"]),
            ("PeerNotice", &[]),
        ],
    )?;
    schema::variants(
        module,
        "Command",
        &[(
            "Command",
            &[
                "id: String",
                "name: String",
                "title: String",
                "shortcut: String",
                "help: String",
                "group: String",
                "usage: String",
                "arguments: Arguments",
                "target: Target",
            ],
        )],
    )?;
    schema::variants(
        module,
        "InputDecision",
        &[
            ("Send", &["text: String"]),
            ("Invoke", &["id: String", "args: String"]),
            ("NoticeText", &["text: String"]),
            ("Reject", &["reason: String"]),
        ],
    )?;
    schema::variants(
        module,
        "Setting",
        &[("Setting", &["value: String", "source: String"])],
    )?;
    schema::variants(
        module,
        "Peer",
        &[
            (
                "Online",
                &["id: String", "status: String", "project_path: String"],
            ),
            ("Unreachable", &["id: String", "error: String"]),
        ],
    )?;
    schema::variants(
        module,
        "Messenger",
        &[(
            "Messenger",
            &[
                "session: String",
                "directory: String",
                "unread: String",
                "received: String",
                "sent: String",
                "acknowledged: String",
                "peers: List(Peer)",
                "recent: List(String)",
            ],
        )],
    )?;
    schema::variants(
        module,
        "Watch",
        &[(
            "Watch",
            &[
                "label: String",
                "state: String",
                "checked: Optional(Int)",
                "pipelines: List(String)",
            ],
        )],
    )?;
    schema::variants(
        module,
        "RecentEvent",
        &[("RecentEvent", &["time: Int", "text: String"])],
    )?;
    schema::variants(
        module,
        "Woodpecker",
        &[(
            "Woodpecker",
            &["watches: List(Watch)", "recent: List(RecentEvent)"],
        )],
    )?;
    schema::variants(
        module,
        "ModelInfo",
        &[(
            "ModelInfo",
            &[
                "provider: String",
                "name: String",
                "effort: String",
                "effort_source: Optional(String)",
                "reasoning_summary: Optional(Setting)",
                "verbosity: Optional(Setting)",
                "service_tier: Optional(Setting)",
                "context: Optional(String)",
                "maximum: Optional(String)",
            ],
        )],
    )?;
    schema::variants(
        module,
        "Environment",
        &[(
            "Environment",
            &[
                "session_id: String",
                "now: Int",
                "model: ModelInfo",
                "messenger: Optional(Messenger)",
                "woodpecker: Optional(Woodpecker)",
            ],
        )],
    )?;
    schema::variants(
        module,
        "Subagent",
        &[(
            "Subagent",
            &[
                "id: String",
                "role: String",
                "message: String",
                "state: String",
                "session: Optional(String)",
                "cwd: Optional(String)",
            ],
        )],
    )
}

pub(super) fn validate_help(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::variants(
        module,
        "Shortcut",
        &[("Shortcut", &["key: String", "description: String"])],
    )?;
    schema::variants(
        module,
        "Section",
        &[("Section", &["title: String", "shortcuts: List(Shortcut)"])],
    )?;
    schema::variants(
        module,
        "View",
        &[(
            "View",
            &[
                "title: String",
                "help: String",
                "empty: String",
                "horizontal: Int",
                "vertical: Int",
                "key_column: Int",
                "sections: List(Section)",
            ],
        )],
    )
}

pub(super) fn validate_preview(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::variants(
        module,
        "Preview",
        &[("Card", &["text: String"]), ("Unknown", &[])],
    )
}

fn arguments(value: &Value) -> Result<Arguments, String> {
    match parts(value)? {
        (0, []) => Ok(Arguments::None),
        (1, []) => Ok(Arguments::Optional),
        (2, []) => Ok(Arguments::Required),
        _ => {
            let reason = "commands.gleam: invalid arguments policy".to_owned();
            Err(reason)
        }
    }
}

fn target(value: &Value) -> Result<Target, String> {
    let result = match parts(value)? {
        (0, []) => Target::ApiKeys,
        (1, []) => Target::Cache,
        (2, []) => Target::Context,
        (3, []) => Target::Continue,
        (4, [binding]) => {
            let action = editor::binding(binding)?;
            Target::Editor(action)
        }
        (5, []) => Target::Extension,
        (6, []) => Target::Help,
        (7, []) => Target::Instructions,
        (8, []) => Target::Job,
        (9, []) => Target::Jobs,
        (10, []) => Target::Log,
        (11, [Value::Text(action)])
            if !action.trim().is_empty() && !action.starts_with("choose:") =>
        {
            let name = action.to_string();
            Target::Model(name)
        }
        (12, []) => Target::New,
        (13, []) => Target::Notice,
        (14, []) => Target::Omit,
        (15, []) => Target::Palette,
        (16, []) => Target::Preview,
        (17, []) => Target::Reference,
        (18, []) => Target::ReferenceCurrent,
        (19, []) => Target::Reload,
        (20, []) => Target::Restore,
        (21, []) => Target::Resume,
        (22, []) => Target::Sessions,
        (23, []) => Target::StopJob,
        (24, []) => Target::Subagents,
        (25, []) => Target::Usage,
        (26, []) => Target::Workflow,
        (28, []) => Target::PeerNotice,
        (27, [Value::Text(id)]) => {
            let alias = command_id(id)?;
            Target::Alias(alias)
        }
        _ => {
            let reason = "commands.gleam: invalid command target".to_owned();
            return Err(reason);
        }
    };
    Ok(result)
}

fn entry(value: &Value) -> Result<Entry, String> {
    let (
        _,
        [
            Value::Text(id),
            Value::Text(name),
            Value::Text(title),
            Value::Text(shortcut),
            Value::Text(help),
            Value::Text(group),
            Value::Text(usage),
            args,
            action,
        ],
    ) = parts(value)?
    else {
        let reason = "commands.gleam: invalid command entry".to_owned();
        return Err(reason);
    };
    if title.trim().is_empty() {
        let reason = format!("commands.gleam: command '{name}' requires a title");
        return Err(reason);
    }
    let parsed_id = command_id(id)?;
    let parsed_name = slash_name(name)?;
    let parsed_args = arguments(args)?;
    let parsed_target = target(action)?;
    let item = Entry {
        id: parsed_id,
        name: parsed_name,
        title: title.to_string(),
        shortcut: shortcut.to_string(),
        help: help.to_string(),
        group: group.to_string(),
        usage: usage.to_string(),
        arguments: parsed_args,
        target: parsed_target,
    };
    Ok(item)
}

fn module_source(modules: &[Module], name: &str) -> Result<String, String> {
    modules
        .iter()
        .find(|module| module.name == name)
        .map(|module| module.source.clone())
        .ok_or_else(|| format!("Missing source for module {name}"))
}

fn load_registry(program: &run::Program, modules: &[Module]) -> Result<Option<Active>, String> {
    let value = boundary::enter(program, modules, "registry", Value::Nil)?;
    let items = list(&value, entry)?;
    let registry = build_registry(items)?;
    let source = module_source(modules, "commands")?;
    let active = Active { registry, source };
    let wrapped = Some(active);
    Ok(wrapped)
}

fn decode_transform(
    program: &run::Program,
    modules: &[Module],
    draft: &str,
) -> Result<InputDecision, String> {
    let input = text(draft);
    let value = boundary::enter(program, modules, "transform", input)?;
    let decision = match parts(&value)? {
        (0, [Value::Text(body)]) => {
            let content = body.to_string();
            InputDecision::Send(content)
        }
        (1, [Value::Text(id), Value::Text(args)]) => {
            let parsed_id = command_id(id)?;
            InputDecision::Invoke {
                id: parsed_id,
                args: args.to_string(),
            }
        }
        (2, [Value::Text(body)]) => {
            let content = body.to_string();
            InputDecision::Notice(content)
        }
        (3, [Value::Text(reason)]) => {
            let message = reason.to_string();
            InputDecision::Reject(message)
        }
        _ => {
            let reason = "commands.gleam: invalid input decision".to_owned();
            return Err(reason);
        }
    };
    Ok(decision)
}

fn encode_setting(setting: &Setting) -> Value {
    let value = text(&setting.value);
    let source = text(&setting.source);
    variant(0, [value, source])
}

fn encode_peer(peer: &Peer) -> Value {
    match peer {
        Peer::Online {
            id,
            status,
            project_path,
        } => {
            let id = text(id);
            let status = text(status);
            let path = text(project_path);
            variant(0, [id, status, path])
        }
        Peer::Unreachable { id, error } => {
            let id = text(id);
            let error = text(error);
            variant(1, [id, error])
        }
    }
}

fn encode_messenger(data: &Messenger) -> Value {
    let peer_values = data.peers.iter().map(encode_peer);
    let peers = run::list(peer_values, None);
    let recent_values = data.recent.iter().map(|row| text(row));
    let recent = run::list(recent_values, None);
    let session = text(&data.session);
    let directory = text(&data.directory);
    let unread = text(&data.unread);
    let received = text(&data.received);
    let sent = text(&data.sent);
    let acknowledged = text(&data.acknowledged);
    variant(
        0,
        [
            session,
            directory,
            unread,
            received,
            sent,
            acknowledged,
            peers,
            recent,
        ],
    )
}

fn encode_watch(watch: &Watch) -> Value {
    let pipeline_values = watch.pipelines.iter().map(|row| text(row));
    let pipelines = run::list(pipeline_values, None);
    let label = text(&watch.label);
    let state = text(&watch.state);
    let checked = optional(watch.checked, Value::Integer);
    variant(0, [label, state, checked, pipelines])
}

fn encode_recent(event: &RecentEvent) -> Value {
    let time = Value::Integer(event.time);
    let body = text(&event.text);
    variant(0, [time, body])
}

fn encode_woodpecker(data: &Woodpecker) -> Value {
    let watch_values = data.watches.iter().map(encode_watch);
    let watches = run::list(watch_values, None);
    let recent_values = data.recent.iter().map(encode_recent);
    let recent = run::list(recent_values, None);
    variant(0, [watches, recent])
}

fn encode_model(model: &ModelInfo) -> Value {
    let provider = text(&model.provider);
    let name = text(&model.name);
    let effort = text(&model.effort);
    let source = model.effort_source.as_deref();
    let effort_source = optional(source, text);
    let summary = model.reasoning_summary.as_ref();
    let reasoning_summary = optional(summary, encode_setting);
    let verb = model.verbosity.as_ref();
    let verbosity = optional(verb, encode_setting);
    let tier = model.service_tier.as_ref();
    let service_tier = optional(tier, encode_setting);
    let ctx = model.context.as_deref();
    let context = optional(ctx, text);
    let max = model.maximum.as_deref();
    let maximum = optional(max, text);
    variant(
        0,
        [
            provider,
            name,
            effort,
            effort_source,
            reasoning_summary,
            verbosity,
            service_tier,
            context,
            maximum,
        ],
    )
}

fn encode_context(ctx: &Context) -> Value {
    let session_id = text(&ctx.session_id);
    let now = Value::Integer(ctx.now);
    let model = encode_model(&ctx.model);
    let msg = ctx.messenger.as_ref();
    let messenger = optional(msg, encode_messenger);
    let wp = ctx.woodpecker.as_ref();
    let woodpecker = optional(wp, encode_woodpecker);
    variant(0, [session_id, now, model, messenger, woodpecker])
}

fn run_execute(
    program: &run::Program,
    modules: &[Module],
    request: &ExecuteRequest,
) -> Result<String, String> {
    let id_text = id_str(&request.id);
    let id = text(id_text);
    let args = text(&request.args);
    let ctx = encode_context(&request.context);
    let tuple = [id, args, ctx].into();
    let payload = Value::Tuple(tuple);
    let value = boundary::enter(program, modules, "execute", payload)?;
    let Value::Text(output) = value else {
        let reason = "commands.gleam: execute must return text".to_owned();
        return Err(reason);
    };
    let text = output.to_string();
    Ok(text)
}

fn encode_subagent(agent: &Subagent) -> Value {
    let id = text(&agent.id);
    let role = text(&agent.role);
    let message = text(&agent.message);
    let state = text(&agent.state);
    let sess = agent.session.as_deref();
    let session = optional(sess, text);
    let dir = agent.cwd.as_deref();
    let cwd = optional(dir, text);
    variant(0, [id, role, message, state, session, cwd])
}

fn run_subagents(
    program: &run::Program,
    modules: &[Module],
    agents: &[Subagent],
) -> Result<String, String> {
    let values = agents.iter().map(encode_subagent);
    let payload = run::list(values, None);
    let value = boundary::enter(program, modules, "subagent_report", payload)?;
    let Value::Text(output) = value else {
        let reason = "commands.gleam: subagent_report must return text".to_owned();
        return Err(reason);
    };
    let text = output.to_string();
    Ok(text)
}

fn help_shortcut(value: &Value) -> Result<HelpShortcut, String> {
    let (_, [Value::Text(key), Value::Text(description)]) = parts(value)? else {
        let reason = "help.gleam: invalid shortcut".to_owned();
        return Err(reason);
    };
    let item = HelpShortcut {
        key: key.to_string(),
        description: description.to_string(),
    };
    Ok(item)
}

fn help_section(value: &Value) -> Result<HelpSection, String> {
    let (_, [Value::Text(title), shortcuts]) = parts(value)? else {
        let reason = "help.gleam: invalid section".to_owned();
        return Err(reason);
    };
    let items = list(shortcuts, help_shortcut)?;
    let section = HelpSection {
        title: title.to_string(),
        shortcuts: items,
    };
    Ok(section)
}

fn render_help(program: &run::Program, modules: &[Module]) -> Result<Option<HelpView>, String> {
    let value = boundary::enter(program, modules, "render", Value::Nil)?;
    let (
        _,
        [
            Value::Text(title),
            Value::Text(help),
            Value::Text(empty),
            Value::Integer(horizontal),
            Value::Integer(vertical),
            Value::Integer(key_column),
            sections,
        ],
    ) = parts(&value)?
    else {
        let reason = "help.gleam: invalid help view".to_owned();
        return Err(reason);
    };
    if title.trim().is_empty() {
        let reason = "help.gleam: title must not be empty".to_owned();
        return Err(reason);
    }
    let horizontal = u16::try_from(*horizontal).map_err(|error| error.to_string())?;
    let vertical = u16::try_from(*vertical).map_err(|error| error.to_string())?;
    let column = u16::try_from(*key_column).map_err(|error| error.to_string())?;
    let key_column = NonZeroU16::new(column)
        .ok_or_else(|| "help.gleam: key_column must be positive".to_owned())?;
    let parsed_sections = list(sections, help_section)?;
    let view = HelpView {
        title: title.to_string(),
        help: help.to_string(),
        empty: empty.to_string(),
        spacing: format!("{horizontal} {vertical}"),
        key_column,
        sections: parsed_sections,
    };
    let wrapped = Some(view);
    Ok(wrapped)
}

fn render_preview(
    program: &run::Program,
    modules: &[Module],
    state: &str,
) -> Result<PreviewResult, String> {
    let input = text(state);
    let value = boundary::enter(program, modules, "render", input)?;
    match parts(&value)? {
        (0, [Value::Text(card)]) => {
            let body = card.to_string();
            let result = PreviewResult::Card(body);
            Ok(result)
        }
        (1, []) => Ok(PreviewResult::Unknown),
        _ => {
            let reason = "preview.gleam: invalid preview result".to_owned();
            Err(reason)
        }
    }
}

fn load_preview(
    program: &run::Program,
    modules: &[Module],
) -> Result<Option<PreviewActive>, String> {
    match render_preview(program, modules, "pending")? {
        PreviewResult::Card(_) | PreviewResult::Unknown => {}
    }
    let source = module_source(modules, "preview")?;
    let active = PreviewActive { source };
    let wrapped = Some(active);
    Ok(wrapped)
}

pub(super) fn answer(
    program: &run::Program,
    modules: &[Module],
    request: Request,
) -> Result<(), Box<dyn std::error::Error>> {
    match request {
        Request::Registry => {
            let result = load_registry(program, modules);
            worker::answer(result)
        }
        Request::Transform(draft) => {
            let result = decode_transform(program, modules, &draft);
            worker::answer(result)
        }
        Request::Execute(req) => {
            let result = run_execute(program, modules, &req);
            worker::answer(result)
        }
        Request::Subagents(agents) => {
            let result = run_subagents(program, modules, &agents);
            worker::answer(result)
        }
        Request::Help => {
            let result = render_help(program, modules);
            worker::answer(result)
        }
        Request::PreviewLoad => {
            let result = load_preview(program, modules);
            worker::answer(result)
        }
        Request::PreviewRender(state) => {
            let result = render_preview(program, modules, &state);
            worker::answer(result)
        }
    }
}
