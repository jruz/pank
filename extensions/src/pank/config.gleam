pub type Optional(a) {
  Absent
  Present(a)
}

pub type AgentsMd {
  NoAgentsMd
  AllAgentsMd
  ProjectAgentsMd
  AgentsMdFile(path: String)
}

pub type SkillDiscovery {
  NoSkillDiscovery
  AllSkills
  ProjectSkills
}

pub type Preference {
  Effort(level: String)
  Fast(enabled: Bool)
  ReasoningSummary(value: String)
  Verbosity(value: String)
  ServiceTier(value: String)
}

pub type Preset {
  Preset(spec: String, preferences: List(Preference))
}

pub fn preset(spec: String) -> Preset {
  Preset(spec: spec, preferences: [])
}

pub type Header {
  Header(name: String, value: String)
}

pub type McpAuth {
  NoAuth
  Bearer(env: String)
  HeaderAuth(name: String, env: String)
}

pub type McpConnection {
  Process(command: List(String), keys: List(String))
  Remote(url: String, authentication: McpAuth, headers: List(Header))
}

pub type McpServer {
  McpServer(name: String, connection: McpConnection)
}

pub type Subagent {
  Subagent(
    name: String,
    system_prompt: String,
    model: Preset,
    tools: List(String),
    load_agents_md: AgentsMd,
    load_skills: SkillDiscovery,
    no_skills: Bool,
    skills: List(String),
    exclude_skills: List(String),
    inject_skills: Bool,
  )
}

pub fn subagent(
  name: String,
  system_prompt: String,
  model: Preset,
  tools: List(String),
) -> Subagent {
  Subagent(
    name: name,
    system_prompt: system_prompt,
    model: model,
    tools: tools,
    load_agents_md: ProjectAgentsMd,
    load_skills: ProjectSkills,
    no_skills: False,
    skills: [],
    exclude_skills: [],
    inject_skills: False,
  )
}

pub type ContextOverride {
  ProviderLimit(provider: String, tokens: Int)
  ModelLimit(provider: String, model: String, tokens: Int)
}

pub type Settings {
  Settings(
    models: List(Preset),
    context_limit: Optional(Int),
    context_overrides: List(ContextOverride),
    edit_strategy: String,
    request_retries: Int,
    response_timeout: Int,
    resume_after_limit: Bool,
    reference_min_tokens: Int,
    refresh_min_tokens: Int,
    spinner: Bool,
    system_prompt: String,
    load_agents_md: AgentsMd,
    load_skills: SkillDiscovery,
    no_skills: Bool,
    skills: List(String),
    exclude_skills: List(String),
    inject_skills: Bool,
    role: Optional(String),
    subagents: List(Subagent),
    mcp_servers: List(McpServer),
  )
}

pub fn defaults() -> Settings {
  Settings(
    models: [preset("codex/gpt-6.3-astra:medium")],
    context_limit: Absent,
    context_overrides: [],
    edit_strategy: "all",
    request_retries: 6,
    response_timeout: 300,
    resume_after_limit: True,
    reference_min_tokens: 20_000,
    refresh_min_tokens: 50_000,
    spinner: False,
    system_prompt: "You are Pank, a coding assistant. Work in the current project.",
    load_agents_md: AllAgentsMd,
    load_skills: AllSkills,
    no_skills: False,
    skills: [],
    exclude_skills: [],
    inject_skills: False,
    role: Absent,
    subagents: [],
    mcp_servers: [],
  )
}

pub type FastMapping {
  FastMapping(key: String, value: String)
}

pub type ModelSpec {
  ModelSpec(
    name: String,
    context: Optional(Int),
    maximum: Optional(String),
    default_effort: Optional(String),
    levels: List(String),
    default_summary: Optional(String),
    summaries: List(String),
    default_verbosity: Optional(String),
    verbosities: List(String),
    default_tier: Optional(String),
    tiers: List(String),
    fast: Optional(FastMapping),
  )
}

pub type ProviderCatalog {
  ProviderCatalog(
    id: String,
    label: String,
    cache_seconds: Optional(Int),
    models: List(ModelSpec),
  )
}

fn configured_limit(provider, model, overrides, fallback) {
  case overrides {
    [] -> fallback
    [ModelLimit(p, m, tokens), ..] if p == provider && m == model ->
      Present(tokens)
    [ProviderLimit(p, tokens), ..rest] if p == provider ->
      configured_limit(provider, model, rest, Present(tokens))
    [_, ..rest] -> configured_limit(provider, model, rest, fallback)
  }
}

pub fn effective_limit(provider, model, window, global, overrides) {
  case window, configured_limit(provider, model, overrides, global) {
    Present(size), Present(limit) if size < limit -> window
    _, Absent -> window
    _, limit -> limit
  }
}

fn limit_models(provider, models: List(ModelSpec), global, overrides) {
  case models {
    [] -> []
    [model, ..rest] -> {
      let limit =
        effective_limit(provider, model.name, model.context, global, overrides)
      [
        ModelSpec(..model, context: limit),
        ..limit_models(provider, rest, global, overrides)
      ]
    }
  }
}

pub fn limit_catalog(catalog: List(ProviderCatalog), global, overrides) {
  case catalog {
    [] -> []
    [provider, ..rest] -> {
      let models = limit_models(provider.id, provider.models, global, overrides)
      [
        ProviderCatalog(..provider, models: models),
        ..limit_catalog(rest, global, overrides)
      ]
    }
  }
}

pub type SavedCatalog {
  SavedCatalog(provider: String, models: List(ModelSpec))
}

pub type ConfiguredPreset {
  ConfiguredPreset(
    provider: String,
    model: String,
    effort: String,
    preset: String,
  )
}

pub type SelectionAction {
  ChoosePreset(index: Int)
  CyclePreset
  RaiseThinking
  LowerThinking
  ToggleFast
  FastUsage
}

pub type SelectionOutcome {
  SelectPreset(index: Int)
  SelectThinking(level: String)
  ToggleSetting(
    key: String,
    value: String,
    on_notice: String,
    off_notice: String,
  )
  RejectSelection(reason: String)
}
