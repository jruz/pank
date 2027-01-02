use crate::{
    boundary::{self, count, optional, text, variant},
    primitives::{self, Module},
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentsMd {
    Disabled,
    All,
    Project,
    File(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillDiscovery {
    Disabled,
    All,
    Project,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Preference {
    Effort(String),
    Fast(bool),
    ReasoningSummary(String),
    Verbosity(String),
    ServiceTier(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preset {
    pub spec: String,
    pub preferences: Vec<Preference>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpAuth {
    None,
    Bearer(String),
    Header { name: String, env: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpConnection {
    Process {
        command: Vec<String>,
        keys: Vec<String>,
    },
    Remote {
        url: String,
        authentication: McpAuth,
        headers: Vec<(String, String)>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServer {
    pub name: String,
    pub connection: McpConnection,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subagent {
    pub name: String,
    pub system_prompt: String,
    pub model: Preset,
    pub tools: Vec<String>,
    pub load_agents_md: AgentsMd,
    pub load_skills: SkillDiscovery,
    pub no_skills: bool,
    pub skills: Vec<String>,
    pub exclude_skills: Vec<String>,
    pub inject_skills: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContextOverride {
    Provider(String, u32),
    Model(String, String, u32),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub context_limit: Option<u32>,
    pub context_overrides: Vec<ContextOverride>,
    pub models: Vec<Preset>,
    pub edit_strategy: String,
    pub request_retries: u32,
    pub response_timeout: u32,
    pub resume_after_limit: bool,
    pub reference_min_tokens: u32,
    pub refresh_min_tokens: u32,
    pub spinner: bool,
    pub system_prompt: String,
    pub load_agents_md: AgentsMd,
    pub load_skills: SkillDiscovery,
    pub no_skills: bool,
    pub skills: Vec<String>,
    pub exclude_skills: Vec<String>,
    pub inject_skills: bool,
    pub role: Option<String>,
    pub subagents: Vec<Subagent>,
    pub mcp_servers: Vec<McpServer>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FastMapping {
    pub key: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSpec {
    pub name: String,
    pub context: Option<u32>,
    pub maximum: Option<String>,
    pub default_effort: Option<String>,
    pub levels: Vec<String>,
    pub default_summary: Option<String>,
    pub summaries: Vec<String>,
    pub default_verbosity: Option<String>,
    pub verbosities: Vec<String>,
    pub default_tier: Option<String>,
    pub tiers: Vec<String>,
    pub fast: Option<FastMapping>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderCatalog {
    pub id: String,
    pub label: String,
    pub cache_seconds: Option<u32>,
    pub models: Vec<ModelSpec>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedCatalog {
    pub provider: String,
    pub models: Vec<ModelSpec>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfiguredPreset {
    pub provider: String,
    pub model: String,
    pub effort: String,
    pub preset: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SelectionAction {
    ChoosePreset(usize),
    CyclePreset,
    RaiseThinking,
    LowerThinking,
    ToggleFast,
    FastUsage,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SelectionOutcome {
    SelectPreset(usize),
    SelectThinking(String),
    ToggleSetting {
        key: String,
        value: String,
        on_notice: String,
        off_notice: String,
    },
    RejectSelection(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelRequest {
    Catalog(
        Vec<SavedCatalog>,
        Vec<ProviderCatalog>,
        Option<u32>,
        Vec<ContextOverride>,
    ),
    Select {
        action: SelectionAction,
        presets: Vec<ConfiguredPreset>,
        current: ConfiguredPreset,
        thinking: Option<String>,
        catalog: Vec<ProviderCatalog>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelReply {
    Catalog(Vec<ProviderCatalog>),
    Selected(SelectionOutcome),
}

const SOURCE: &str = include_str!("../../../../extensions/src/pank/config.gleam");
const CONFIG_ENTRY: &str = "import config
import pank/config as c

pub fn settings(_: Bool) -> c.Settings {
  config.settings()
}";
const MODELS_ENTRY: &str = "import models
import pank/config as c

pub fn catalog(input: #(List(c.SavedCatalog), List(c.ProviderCatalog), c.Optional(Int), List(c.ContextOverride))) -> List(c.ProviderCatalog) {
  models.providers(input.0, input.1) |> c.limit_catalog(input.2, input.3)
}

pub fn select(
  input: #(
    c.SelectionAction,
    List(c.ConfiguredPreset),
    c.ConfiguredPreset,
    c.Optional(String),
    List(c.ProviderCatalog),
  ),
) -> c.SelectionOutcome {
  models.select(input.0, input.1, input.2, input.3, input.4)
}";

pub fn config_modules(source: &str) -> Vec<Module> {
    vec![
        primitives::module("pank/config", SOURCE),
        primitives::module("config", source),
        primitives::module("pank_entry", CONFIG_ENTRY),
    ]
}

pub fn models_modules(source: &str) -> Vec<Module> {
    vec![
        primitives::module("pank/config", SOURCE),
        primitives::module(
            "pank/catalog",
            include_str!("../../../../extensions/src/pank/catalog.gleam"),
        ),
        primitives::module("models", source),
        primitives::module("pank_entry", MODELS_ENTRY),
    ]
}

pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::variants(module, "Optional", &[("Absent", &[]), ("Present", &["a"])])?;
    schema::variants(
        module,
        "AgentsMd",
        &[
            ("NoAgentsMd", &[]),
            ("AllAgentsMd", &[]),
            ("ProjectAgentsMd", &[]),
            ("AgentsMdFile", &["path: String"]),
        ],
    )?;
    schema::variants(
        module,
        "SkillDiscovery",
        &[
            ("NoSkillDiscovery", &[]),
            ("AllSkills", &[]),
            ("ProjectSkills", &[]),
        ],
    )?;
    schema::variants(
        module,
        "Preference",
        &[
            ("Effort", &["level: String"]),
            ("Fast", &["enabled: Bool"]),
            ("ReasoningSummary", &["value: String"]),
            ("Verbosity", &["value: String"]),
            ("ServiceTier", &["value: String"]),
        ],
    )?;
    schema::variants(
        module,
        "Preset",
        &[("Preset", &["spec: String", "preferences: List(Preference)"])],
    )?;
    schema::variants(
        module,
        "Header",
        &[("Header", &["name: String", "value: String"])],
    )?;
    schema::variants(
        module,
        "McpAuth",
        &[
            ("NoAuth", &[]),
            ("Bearer", &["env: String"]),
            ("HeaderAuth", &["name: String", "env: String"]),
        ],
    )?;
    schema::variants(
        module,
        "McpConnection",
        &[
            ("Process", &["command: List(String)", "keys: List(String)"]),
            (
                "Remote",
                &[
                    "url: String",
                    "authentication: McpAuth",
                    "headers: List(Header)",
                ],
            ),
        ],
    )?;
    schema::variants(
        module,
        "McpServer",
        &[("McpServer", &["name: String", "connection: McpConnection"])],
    )?;
    schema::variants(
        module,
        "Subagent",
        &[(
            "Subagent",
            &[
                "name: String",
                "system_prompt: String",
                "model: Preset",
                "tools: List(String)",
                "load_agents_md: AgentsMd",
                "load_skills: SkillDiscovery",
                "no_skills: Bool",
                "skills: List(String)",
                "exclude_skills: List(String)",
                "inject_skills: Bool",
            ],
        )],
    )?;
    schema::variants(
        module,
        "ContextOverride",
        &[
            ("ProviderLimit", &["provider: String", "tokens: Int"]),
            (
                "ModelLimit",
                &["provider: String", "model: String", "tokens: Int"],
            ),
        ],
    )?;
    schema::variants(
        module,
        "Settings",
        &[(
            "Settings",
            &[
                "models: List(Preset)",
                "context_limit: Optional(Int)",
                "context_overrides: List(ContextOverride)",
                "edit_strategy: String",
                "request_retries: Int",
                "response_timeout: Int",
                "resume_after_limit: Bool",
                "reference_min_tokens: Int",
                "refresh_min_tokens: Int",
                "spinner: Bool",
                "system_prompt: String",
                "load_agents_md: AgentsMd",
                "load_skills: SkillDiscovery",
                "no_skills: Bool",
                "skills: List(String)",
                "exclude_skills: List(String)",
                "inject_skills: Bool",
                "role: Optional(String)",
                "subagents: List(Subagent)",
                "mcp_servers: List(McpServer)",
            ],
        )],
    )?;
    schema::variants(
        module,
        "FastMapping",
        &[("FastMapping", &["key: String", "value: String"])],
    )?;
    schema::variants(
        module,
        "ModelSpec",
        &[(
            "ModelSpec",
            &[
                "name: String",
                "context: Optional(Int)",
                "maximum: Optional(String)",
                "default_effort: Optional(String)",
                "levels: List(String)",
                "default_summary: Optional(String)",
                "summaries: List(String)",
                "default_verbosity: Optional(String)",
                "verbosities: List(String)",
                "default_tier: Optional(String)",
                "tiers: List(String)",
                "fast: Optional(FastMapping)",
            ],
        )],
    )?;
    schema::variants(
        module,
        "ProviderCatalog",
        &[(
            "ProviderCatalog",
            &[
                "id: String",
                "label: String",
                "cache_seconds: Optional(Int)",
                "models: List(ModelSpec)",
            ],
        )],
    )?;
    schema::variants(
        module,
        "SavedCatalog",
        &[(
            "SavedCatalog",
            &["provider: String", "models: List(ModelSpec)"],
        )],
    )?;
    schema::variants(
        module,
        "ConfiguredPreset",
        &[(
            "ConfiguredPreset",
            &[
                "provider: String",
                "model: String",
                "effort: String",
                "preset: String",
            ],
        )],
    )?;
    schema::variants(
        module,
        "SelectionAction",
        &[
            ("ChoosePreset", &["index: Int"]),
            ("CyclePreset", &[]),
            ("RaiseThinking", &[]),
            ("LowerThinking", &[]),
            ("ToggleFast", &[]),
            ("FastUsage", &[]),
        ],
    )?;
    schema::variants(
        module,
        "SelectionOutcome",
        &[
            ("SelectPreset", &["index: Int"]),
            ("SelectThinking", &["level: String"]),
            (
                "ToggleSetting",
                &[
                    "key: String",
                    "value: String",
                    "on_notice: String",
                    "off_notice: String",
                ],
            ),
            ("RejectSelection", &["reason: String"]),
        ],
    )
}

fn record<'a>(value: &'a Value, label: &str) -> Result<(usize, &'a [Value]), String> {
    let Value::Record(r) = value else {
        return Err(format!("Expected {label}"));
    };
    Ok((r.shape.index, &r.fields))
}

fn string_value(value: &Value, label: &str) -> Result<String, String> {
    let Value::Text(text) = value else {
        return Err(format!("Expected text for {label}"));
    };
    let owned = text.to_string();
    Ok(owned)
}

fn nonempty_string(value: &Value, label: &str) -> Result<String, String> {
    let text = string_value(value, label)?;
    if text.trim().is_empty() {
        return Err(format!("Expected nonempty {label}"));
    }
    Ok(text)
}

fn bool_value(value: &Value, label: &str) -> Result<bool, String> {
    let Value::Boolean(flag) = value else {
        return Err(format!("Expected boolean for {label}"));
    };
    Ok(*flag)
}

fn u32_value(value: &Value, label: &str) -> Result<u32, String> {
    let Value::Integer(number) = value else {
        return Err(format!("Expected integer for {label}"));
    };
    u32::try_from(*number)
        .map_err(|error| format!("{label} must be zero or a positive integer: {error}"))
}

fn positive_u32(value: &Value, label: &str) -> Result<u32, String> {
    let count = u32_value(value, label)?;
    if count == 0 {
        return Err(format!("{label} must be positive"));
    }
    Ok(count)
}

fn string_list(value: &Value, label: &str, nonempty: bool) -> Result<Vec<String>, String> {
    let Value::List(items) = value else {
        return Err(format!("Expected list for {label}"));
    };
    run::items(items)
        .map(|item| {
            if nonempty {
                nonempty_string(item, label)
            } else {
                string_value(item, label)
            }
        })
        .collect()
}

fn optional_value<T>(
    value: &Value,
    label: &str,
    decode: impl FnOnce(&Value) -> Result<T, String>,
) -> Result<Option<T>, String> {
    match record(value, label)? {
        (0, []) => Ok(None),
        (1, [inner]) => decode(inner).map(Some),
        _ => Err(format!("Invalid optional {label}")),
    }
}

fn agents_md(value: &Value) -> Result<AgentsMd, String> {
    match record(value, "load_agents_md")? {
        (0, []) => Ok(AgentsMd::Disabled),
        (1, []) => Ok(AgentsMd::All),
        (2, []) => Ok(AgentsMd::Project),
        (3, [path]) => {
            let file = nonempty_string(path, "load_agents_md")?;
            let scope = AgentsMd::File(file);
            Ok(scope)
        }
        _ => {
            let reason = "Invalid load_agents_md".into();
            Err(reason)
        }
    }
}

fn skill_discovery(value: &Value) -> Result<SkillDiscovery, String> {
    match record(value, "load_skills")? {
        (0, []) => Ok(SkillDiscovery::Disabled),
        (1, []) => Ok(SkillDiscovery::All),
        (2, []) => Ok(SkillDiscovery::Project),
        _ => {
            let reason = "Invalid load_skills".into();
            Err(reason)
        }
    }
}

fn preference(value: &Value) -> Result<Preference, String> {
    match record(value, "preference")? {
        (0, [level]) => {
            let effort = nonempty_string(level, "effort")?;
            let pref = Preference::Effort(effort);
            Ok(pref)
        }
        (1, [enabled]) => {
            let flag = bool_value(enabled, "fast")?;
            let pref = Preference::Fast(flag);
            Ok(pref)
        }
        (2, [val]) => {
            let summary = nonempty_string(val, "reasoning-summary")?;
            let pref = Preference::ReasoningSummary(summary);
            Ok(pref)
        }
        (3, [val]) => {
            let verbosity = nonempty_string(val, "verbosity")?;
            let pref = Preference::Verbosity(verbosity);
            Ok(pref)
        }
        (4, [val]) => {
            let tier = nonempty_string(val, "service-tier")?;
            let pref = Preference::ServiceTier(tier);
            Ok(pref)
        }
        _ => {
            let reason = "Invalid model preference".into();
            Err(reason)
        }
    }
}

fn preset(value: &Value) -> Result<Preset, String> {
    let (0, [spec, Value::List(prefs)]) = record(value, "preset")? else {
        let reason = "Invalid preset".into();
        return Err(reason);
    };
    let spec = nonempty_string(spec, "preset spec")?;
    let preferences = run::items(prefs)
        .map(preference)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Preset { spec, preferences })
}

fn header(value: &Value) -> Result<(String, String), String> {
    let (0, [name, val]) = record(value, "header")? else {
        let reason = "Invalid MCP header".into();
        return Err(reason);
    };
    let key = nonempty_string(name, "header name")?;
    let val = string_value(val, "header value")?;
    Ok((key, val))
}

fn mcp_auth(value: &Value) -> Result<McpAuth, String> {
    match record(value, "authentication")? {
        (0, []) => Ok(McpAuth::None),
        (1, [env]) => {
            let var = nonempty_string(env, "authentication env")?;
            let auth = McpAuth::Bearer(var);
            Ok(auth)
        }
        (2, [name, env]) => {
            let header = nonempty_string(name, "authentication header")?;
            let var = nonempty_string(env, "authentication env")?;
            Ok(McpAuth::Header {
                name: header,
                env: var,
            })
        }
        _ => {
            let reason = "Invalid MCP authentication".into();
            Err(reason)
        }
    }
}

fn mcp_server(value: &Value) -> Result<McpServer, String> {
    let (0, [name, connection]) = record(value, "mcp_server")? else {
        let reason = "Invalid MCP server".into();
        return Err(reason);
    };
    let name = nonempty_string(name, "mcp-servers name")?;
    let connection = match record(connection, "mcp connection")? {
        (0, [command, keys]) => {
            let command = string_list(command, "mcp command", true)?;
            if command.is_empty() {
                return Err(format!("mcp-servers: command must not be empty for {name}"));
            }
            let keys = string_list(keys, "mcp keys", true)?;
            McpConnection::Process { command, keys }
        }
        (1, [url, auth, Value::List(headers)]) => {
            let url = nonempty_string(url, "mcp url")?;
            let authentication = mcp_auth(auth)?;
            let headers = run::items(headers)
                .map(header)
                .collect::<Result<Vec<_>, _>>()?;
            McpConnection::Remote {
                url,
                authentication,
                headers,
            }
        }
        _ => return Err(format!("mcp-servers: invalid connection for {name}")),
    };
    Ok(McpServer { name, connection })
}

fn subagent(value: &Value) -> Result<Subagent, String> {
    let (
        0,
        [
            name,
            system_prompt,
            model,
            tools,
            load_agents_md,
            load_skills,
            no_skills,
            skills,
            exclude_skills,
            inject_skills,
        ],
    ) = record(value, "subagent")?
    else {
        let reason = "Invalid subagent".into();
        return Err(reason);
    };
    let name = nonempty_string(name, "subagent name")?;
    let system_prompt = nonempty_string(system_prompt, "subagent system-prompt")?;
    let model = preset(model)?;
    let tools = string_list(tools, "subagent tools", true)?;
    let mut seen = BTreeSet::new();
    for tool in &tools {
        let name_ref = tool.as_str();
        if !seen.insert(name_ref) {
            return Err(format!("Duplicate tool '{tool}' for subagent '{name}'"));
        }
    }
    let load_agents_md = agents_md(load_agents_md)?;
    let load_skills = skill_discovery(load_skills)?;
    let no_skills = bool_value(no_skills, "no_skills")?;
    let skills = string_list(skills, "skills", true)?;
    let exclude_skills = string_list(exclude_skills, "exclude_skills", true)?;
    let inject_skills = bool_value(inject_skills, "inject_skills")?;
    Ok(Subagent {
        name,
        system_prompt,
        model,
        tools,
        load_agents_md,
        load_skills,
        no_skills,
        skills,
        exclude_skills,
        inject_skills,
    })
}

fn context_override(value: &Value) -> Result<ContextOverride, String> {
    match record(value, "context_overrides")? {
        (0, [provider, tokens]) => {
            let id = nonempty_string(provider, "ProviderLimit provider")?;
            let limit = positive_u32(tokens, "ProviderLimit tokens")?;
            let entry = ContextOverride::Provider(id, limit);
            Ok(entry)
        }
        (1, [provider, model, tokens]) => {
            let id = nonempty_string(provider, "ModelLimit provider")?;
            let name = nonempty_string(model, "ModelLimit model")?;
            let limit = positive_u32(tokens, "ModelLimit tokens")?;
            let entry = ContextOverride::Model(id, name, limit);
            Ok(entry)
        }
        _ => {
            let reason = "Invalid context override".into();
            Err(reason)
        }
    }
}

fn encode_override(entry: &ContextOverride) -> Value {
    match entry {
        ContextOverride::Provider(provider, tokens) => variant(0, [text(provider), count(*tokens)]),
        ContextOverride::Model(provider, model, tokens) => {
            variant(1, [text(provider), text(model), count(*tokens)])
        }
    }
}

pub(super) fn settings(program: &run::Program, modules: &[Module]) -> Result<Settings, String> {
    let input = Value::Boolean(true);
    let reply = boundary::enter(program, modules, "settings", input)?;
    let (
        0,
        [
            Value::List(models),
            context_limit,
            Value::List(overrides),
            edit_strategy,
            request_retries,
            response_timeout,
            resume_after_limit,
            reference_min_tokens,
            refresh_min_tokens,
            spinner,
            system_prompt,
            load_agents_md,
            load_skills,
            no_skills,
            skills,
            exclude_skills,
            inject_skills,
            role,
            Value::List(subagents),
            Value::List(mcp_servers),
        ],
    ) = record(&reply, "Settings")?
    else {
        let reason = "Invalid Settings record".into();
        return Err(reason);
    };
    let context_limit = optional_value(context_limit, "context_limit", |v| {
        positive_u32(v, "context_limit")
    })?;
    let context_overrides = run::items(overrides)
        .map(context_override)
        .collect::<Result<Vec<_>, _>>()?;
    let models = run::items(models)
        .map(preset)
        .collect::<Result<Vec<_>, _>>()?;
    if models.is_empty() {
        let reason = "config.gleam: models must not be empty".into();
        return Err(reason);
    }
    let subagents = run::items(subagents)
        .map(subagent)
        .collect::<Result<Vec<_>, _>>()?;
    let mcp_servers = run::items(mcp_servers)
        .map(mcp_server)
        .collect::<Result<Vec<_>, _>>()?;
    let mut names = BTreeSet::new();
    for server in &mcp_servers {
        let name_ref = server.name.as_str();
        if !names.insert(name_ref) {
            return Err(format!("Duplicate MCP server: {}", server.name));
        }
    }
    let edit_strategy = nonempty_string(edit_strategy, "edit_strategy")?;
    let request_retries = u32_value(request_retries, "request_retries")?;
    let response_timeout = u32_value(response_timeout, "response_timeout")?;
    let resume_after_limit = bool_value(resume_after_limit, "resume_after_limit")?;
    let reference_min_tokens = u32_value(reference_min_tokens, "reference_min_tokens")?;
    let refresh_min_tokens = u32_value(refresh_min_tokens, "refresh_min_tokens")?;
    let spinner = bool_value(spinner, "spinner")?;
    let system_prompt = nonempty_string(system_prompt, "system_prompt")?;
    let load_agents_md = agents_md(load_agents_md)?;
    let load_skills = skill_discovery(load_skills)?;
    let no_skills = bool_value(no_skills, "no_skills")?;
    let skills = string_list(skills, "skills", true)?;
    let exclude_skills = string_list(exclude_skills, "exclude_skills", true)?;
    let inject_skills = bool_value(inject_skills, "inject_skills")?;
    let role = optional_value(role, "role", |v| nonempty_string(v, "role"))?;
    Ok(Settings {
        context_limit,
        context_overrides,
        models,
        edit_strategy,
        request_retries,
        response_timeout,
        resume_after_limit,
        reference_min_tokens,
        refresh_min_tokens,
        spinner,
        system_prompt,
        load_agents_md,
        load_skills,
        no_skills,
        skills,
        exclude_skills,
        inject_skills,
        role,
        subagents,
        mcp_servers,
    })
}

fn encode_fast(mapping: &FastMapping) -> Value {
    let key = text(&mapping.key);
    let val = text(&mapping.value);
    variant(0, [key, val])
}

fn encode_spec(spec: &ModelSpec) -> Value {
    let strings = |items: &[String]| {
        let encoded = items.iter().map(|s| text(s));
        run::list(encoded, None)
    };
    let name = text(&spec.name);
    let context = optional(spec.context, |n| {
        let wide = i64::from(n);
        count(wide)
    });
    let maximum_ref = spec.maximum.as_deref();
    let maximum = optional(maximum_ref, text);
    let effort_ref = spec.default_effort.as_deref();
    let default_effort = optional(effort_ref, text);
    let levels = strings(&spec.levels);
    let summary_ref = spec.default_summary.as_deref();
    let default_summary = optional(summary_ref, text);
    let summaries = strings(&spec.summaries);
    let verbosity_ref = spec.default_verbosity.as_deref();
    let default_verbosity = optional(verbosity_ref, text);
    let verbosities = strings(&spec.verbosities);
    let tier_ref = spec.default_tier.as_deref();
    let default_tier = optional(tier_ref, text);
    let tiers = strings(&spec.tiers);
    let fast_ref = spec.fast.as_ref();
    let fast = optional(fast_ref, encode_fast);
    variant(
        0,
        [
            name,
            context,
            maximum,
            default_effort,
            levels,
            default_summary,
            summaries,
            default_verbosity,
            verbosities,
            default_tier,
            tiers,
            fast,
        ],
    )
}

fn encode_saved(saved: &SavedCatalog) -> Value {
    let provider = text(&saved.provider);
    let encoded = saved.models.iter().map(encode_spec);
    let models = run::list(encoded, None);
    variant(0, [provider, models])
}

fn encode_catalog(catalog: &ProviderCatalog) -> Value {
    let id = text(&catalog.id);
    let label = text(&catalog.label);
    let cache_seconds = optional(catalog.cache_seconds, |n| {
        let wide = i64::from(n);
        count(wide)
    });
    let encoded = catalog.models.iter().map(encode_spec);
    let models = run::list(encoded, None);
    variant(0, [id, label, cache_seconds, models])
}

fn encode_configured(preset: &ConfiguredPreset) -> Value {
    let provider = text(&preset.provider);
    let model = text(&preset.model);
    let effort = text(&preset.effort);
    let label = text(&preset.preset);
    variant(0, [provider, model, effort, label])
}

fn encode_action(action: &SelectionAction) -> Result<Value, String> {
    let value = match action {
        SelectionAction::ChoosePreset(index) => {
            let idx = i64::try_from(*index)
                .map_err(|error| format!("Preset index out of range: {error}"))?;
            let number = count(idx);
            variant(0, [number])
        }
        SelectionAction::CyclePreset => variant(1, []),
        SelectionAction::RaiseThinking => variant(2, []),
        SelectionAction::LowerThinking => variant(3, []),
        SelectionAction::ToggleFast => variant(4, []),
        SelectionAction::FastUsage => variant(5, []),
    };
    Ok(value)
}

fn decode_fast(value: &Value) -> Result<FastMapping, String> {
    let (0, [key, val]) = record(value, "FastMapping")? else {
        let reason = "Invalid FastMapping".into();
        return Err(reason);
    };
    let key = nonempty_string(key, "fast key")?;
    let value = nonempty_string(val, "fast value")?;
    Ok(FastMapping { key, value })
}

fn decode_spec(value: &Value) -> Result<ModelSpec, String> {
    let (
        0,
        [
            name,
            context,
            maximum,
            default_effort,
            levels,
            default_summary,
            summaries,
            default_verbosity,
            verbosities,
            default_tier,
            tiers,
            fast,
        ],
    ) = record(value, "ModelSpec")?
    else {
        let reason = "Invalid ModelSpec".into();
        return Err(reason);
    };
    let name = nonempty_string(name, "model name")?;
    let levels = string_list(levels, "model levels", true)?;
    if levels.is_empty() {
        return Err(format!("Model {name} must declare at least one level"));
    }
    let context = optional_value(context, "context", |v| positive_u32(v, "context"))?;
    let maximum = optional_value(maximum, "maximum", |v| nonempty_string(v, "maximum"))?;
    let default_effort = optional_value(default_effort, "default_effort", |v| {
        nonempty_string(v, "default_effort")
    })?;
    let default_summary = optional_value(default_summary, "default_summary", |v| {
        nonempty_string(v, "default_summary")
    })?;
    let summaries = string_list(summaries, "summaries", true)?;
    let default_verbosity = optional_value(default_verbosity, "default_verbosity", |v| {
        nonempty_string(v, "default_verbosity")
    })?;
    let verbosities = string_list(verbosities, "verbosities", true)?;
    let default_tier = optional_value(default_tier, "default_tier", |v| {
        nonempty_string(v, "default_tier")
    })?;
    let tiers = string_list(tiers, "tiers", true)?;
    let fast = optional_value(fast, "fast", decode_fast)?;
    Ok(ModelSpec {
        name,
        context,
        maximum,
        default_effort,
        levels,
        default_summary,
        summaries,
        default_verbosity,
        verbosities,
        default_tier,
        tiers,
        fast,
    })
}

fn decode_catalog(value: &Value) -> Result<ProviderCatalog, String> {
    let (0, [id, label, cache_seconds, Value::List(models)]) = record(value, "ProviderCatalog")?
    else {
        let reason = "Invalid ProviderCatalog".into();
        return Err(reason);
    };
    let id = nonempty_string(id, "provider id")?;
    let label = nonempty_string(label, "provider label")?;
    let cache_seconds = optional_value(cache_seconds, "cache_seconds", |v| {
        positive_u32(v, "cache_seconds")
    })?;
    let models = run::items(models)
        .map(decode_spec)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ProviderCatalog {
        id,
        label,
        cache_seconds,
        models,
    })
}

fn decode_outcome(value: &Value) -> Result<SelectionOutcome, String> {
    match record(value, "SelectionOutcome")? {
        (0, [Value::Integer(index)]) => {
            let index = usize::try_from(*index)
                .map_err(|error| format!("Selection preset index must be non-negative: {error}"))?;
            let selected = SelectionOutcome::SelectPreset(index);
            Ok(selected)
        }
        (1, [level]) => {
            let effort = nonempty_string(level, "thinking level")?;
            let selected = SelectionOutcome::SelectThinking(effort);
            Ok(selected)
        }
        (2, [key, val, on_notice, off_notice]) => {
            let key = nonempty_string(key, "setting key")?;
            let value = nonempty_string(val, "setting value")?;
            let on_notice = nonempty_string(on_notice, "on_notice")?;
            let off_notice = nonempty_string(off_notice, "off_notice")?;
            Ok(SelectionOutcome::ToggleSetting {
                key,
                value,
                on_notice,
                off_notice,
            })
        }
        (3, [reason]) => {
            let message = nonempty_string(reason, "rejection reason")?;
            let rejected = SelectionOutcome::RejectSelection(message);
            Ok(rejected)
        }
        _ => {
            let reason = "Invalid SelectionOutcome".into();
            Err(reason)
        }
    }
}

pub(super) fn models(
    program: &run::Program,
    modules: &[Module],
    request: ModelRequest,
) -> Result<ModelReply, String> {
    match request {
        ModelRequest::Catalog(saved, custom, global, overrides) => {
            let encoded = saved.iter().map(encode_saved);
            let stored = run::list(encoded, None);
            let entries = custom.iter().map(encode_catalog);
            let profiles = run::list(entries, None);
            let limit = optional(global, count);
            let entries = overrides.iter().map(encode_override);
            let limits = run::list(entries, None);
            let fields = [stored, profiles, limit, limits].into();
            let input = Value::Tuple(fields);
            let reply = boundary::enter(program, modules, "catalog", input)?;
            let Value::List(items) = reply else {
                let reason = "Expected provider catalog list".into();
                return Err(reason);
            };
            let providers = run::items(&items)
                .map(decode_catalog)
                .collect::<Result<Vec<_>, _>>()?;
            let mut seen = BTreeSet::new();
            for provider in &providers {
                let id_ref = provider.id.as_str();
                if !seen.insert(id_ref) {
                    return Err(format!("Duplicate provider in catalog: {}", provider.id));
                }
            }
            let result = ModelReply::Catalog(providers);
            Ok(result)
        }
        ModelRequest::Select {
            action,
            presets,
            current,
            thinking,
            catalog,
        } => {
            let encoded_action = encode_action(&action)?;
            let preset_iter = presets.iter().map(encode_configured);
            let encoded_presets = run::list(preset_iter, None);
            let encoded_current = encode_configured(&current);
            let thinking_ref = thinking.as_deref();
            let encoded_thinking = optional(thinking_ref, text);
            let catalog_iter = catalog.iter().map(encode_catalog);
            let encoded_catalog = run::list(catalog_iter, None);
            let fields = [
                encoded_action,
                encoded_presets,
                encoded_current,
                encoded_thinking,
                encoded_catalog,
            ];
            let tuple = fields.into();
            let input = Value::Tuple(tuple);
            let reply = boundary::enter(program, modules, "select", input)?;
            let outcome = decode_outcome(&reply)?;
            let result = ModelReply::Selected(outcome);
            Ok(result)
        }
    }
}
