use crate::{
    catalogs, config, edit, instructions,
    modules::{self, Extension},
    provider::{self, Provider},
    roles, skills,
};
use pank_gleam::{
    Session,
    contracts::{
        self, Feature,
        config::{
            self as contract, ConfiguredPreset, ModelReply, ModelRequest, ModelSpec, Preference,
            Preset, ProviderCatalog, SavedCatalog, SelectionAction, SelectionOutcome,
        },
    },
};
use std::{
    collections::{BTreeSet, HashMap},
    io, path,
    time::Duration,
};

#[derive(Clone)]
pub struct AllowedSettings(HashMap<String, Vec<String>>);

#[derive(Clone)]
pub struct Details {
    pub cache_seconds: Option<u32>,
    pub context: std::num::NonZeroU32,
    pub label: String,
}

#[derive(Clone)]
pub struct Choice {
    pub allowed: AllowedSettings,
    pub details: Details,
    pub levels: Vec<String>,
    pub preset: Provider,
    pub thinking: Option<provider::ThinkingLevel>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Sources {
    pub catalogs: contracts::Imports,
    pub config: String,
    pub customized_config: bool,
    pub models: String,
    pub providers: crate::providers::Revisions,
    pub saved: Vec<SavedCatalog>,
}

pub enum Target {
    Configured,
    Saved { preset: Preset, fast: Option<bool> },
}

pub struct Prepared {
    pub bindings: BTreeSet<String>,
    pub catalog: Vec<ProviderCatalog>,
    pub default: Choice,
    pub default_override: Option<Preset>,
    pub edit_strategy: edit::Strategy,
    pub mcp_servers: Vec<contract::McpServer>,
    pub presets: Vec<Provider>,
    pub profile: instructions::Profile,
    pub reference_min_tokens: u32,
    pub refresh_min_tokens: u32,
    pub request_retries: u32,
    pub response_timeout: Option<Duration>,
    pub resume_after_limit: bool,
    pub role: Option<roles::Role>,
    pub roles: Result<roles::Roles, roles::Error>,
    pub sources: Sources,
    pub spinner: bool,
}

pub struct ModelChange {
    pub choice: Choice,
    pub notice: Option<String>,
}

struct OptionResolution<'spec> {
    default_val: Option<&'spec str>,
    explicit_pref: Option<&'spec str>,
    fast: Option<bool>,
    fast_mapping: Option<&'spec contract::FastMapping>,
    name: &'static str,
    spec_path: &'spec str,
    supported: &'spec [String],
}

struct ParsedPreferences<'pref> {
    effort: Option<&'pref str>,
    fast: Option<bool>,
    summary: Option<&'pref str>,
    tier: Option<&'pref str>,
    verbosity: Option<&'pref str>,
}

pub async fn bootstrap(session: &Session) -> io::Result<Prepared> {
    let sources = Sources {
        catalogs: config::bundled_registrations("catalog.gleam"),
        config: modules::source(Extension::Config).to_owned(),
        customized_config: false,
        models: modules::source(Extension::Models).to_owned(),
        providers: crate::providers::Revisions::new(),
        saved: Vec::new(),
    };
    let options = config::Options::default();
    evaluate_sources(session, sources, &options).await
}

pub async fn read_sources(directory: &path::Path) -> io::Result<Sources> {
    let (config, customized_config) = match config::read_settings().await? {
        Some(text) => (text, true),
        None => (modules::source(Extension::Config).to_owned(), false),
    };
    let models = modules::read_gleam(directory, Extension::Models).await?;
    let catalogs = config::registrations(directory, "catalog.gleam").await?;
    let saved = catalogs::load_all().await.map_err(io::Error::other)?;
    let providers = crate::providers::revisions(directory).await?;
    Ok(Sources {
        catalogs,
        config,
        customized_config,
        models,
        providers,
        saved,
    })
}

pub async fn load_config(session: &Session) -> io::Result<contract::Settings> {
    let source = match config::read_settings().await? {
        Some(text) => text,
        None => modules::source(Extension::Config).to_owned(),
    };
    let mut session = session.clone();
    let mut feature = contracts::load(&mut session, &contract::CONFIG, &source)
        .await
        .map_err(io::Error::other)?;
    contracts::request(&mut feature, ())
        .await
        .map_err(io::Error::other)
}

pub async fn evaluate_sources(
    session: &Session,
    sources: Sources,
    options: &config::Options,
) -> io::Result<Prepared> {
    let mut session = session.clone();
    let mut config_feature = contracts::load(&mut session, &contract::CONFIG, &sources.config)
        .await
        .map_err(io::Error::other)?;
    let settings = contracts::request(&mut config_feature, ())
        .await
        .map_err(io::Error::other)?;
    let mut models_feature = contracts::load_with_imports(
        &mut session,
        &contract::MODELS,
        &sources.models,
        &sources.catalogs,
    )
    .await
    .map_err(io::Error::other)?;
    let saved = sources.saved.clone();
    let custom = crate::providers::declarations(&mut session, &sources.providers).await?;
    let overrides = settings.context_overrides.clone();
    let request = ModelRequest::Catalog(saved, custom, settings.context_limit, overrides);
    let ModelReply::Catalog(catalog) = contracts::request(&mut models_feature, request)
        .await
        .map_err(io::Error::other)?
    else {
        let error = io::Error::other("models.gleam: expected provider catalog");
        return Err(error);
    };
    let bindings = if sources.customized_config {
        let source = modules::source(Extension::Config);
        let mut bundled = contracts::load(&mut session, &contract::CONFIG, source)
            .await
            .map_err(io::Error::other)?;
        let defaults = contracts::request(&mut bundled, ())
            .await
            .map_err(io::Error::other)?;
        compute_bindings(&settings, &defaults)
    } else {
        BTreeSet::new()
    };
    assemble(&settings, catalog, sources, options, bindings)
}

fn find_provider<'catalog>(
    catalog: &'catalog [ProviderCatalog],
    id: &str,
) -> io::Result<&'catalog ProviderCatalog> {
    catalog.iter().find(|entry| entry.id == id).ok_or_else(|| {
        let known = catalog
            .iter()
            .map(|entry| entry.id.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let reason = format!("unknown provider {id}, expected one of: {known}");
        io::Error::other(reason)
    })
}

fn find_model<'catalog>(
    provider: &'catalog ProviderCatalog,
    model: &str,
) -> io::Result<&'catalog ModelSpec> {
    provider
        .models
        .iter()
        .find(|entry| entry.name == model)
        .ok_or_else(|| {
            let known = provider
                .models
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let reason = format!(
                "unknown model {}/{model}, expected one of: {known}",
                provider.id
            );
            io::Error::other(reason)
        })
}

fn preference_key(preference: &Preference) -> &'static str {
    match preference {
        Preference::Effort(_) => "effort",
        Preference::Fast(_) => "fast",
        Preference::ReasoningSummary(_) => "reasoning-summary",
        Preference::Verbosity(_) => "verbosity",
        Preference::ServiceTier(_) => "service-tier",
    }
}

fn format_preset(preset: &Preset) -> String {
    if preset.preferences.is_empty() {
        return preset.spec.clone();
    }
    let prefs = preset
        .preferences
        .iter()
        .map(|pref| match pref {
            Preference::Effort(level) => format!("(effort \"{level}\")"),
            Preference::Fast(enabled) => format!("(fast {})", if *enabled { "#t" } else { "#f" }),
            Preference::ReasoningSummary(val) => format!("(reasoning-summary \"{val}\")"),
            Preference::Verbosity(val) => format!("(verbosity \"{val}\")"),
            Preference::ServiceTier(val) => format!("(service-tier \"{val}\")"),
        })
        .collect::<Vec<_>>()
        .join(" ");
    format!("(\"{}\" {prefs})", preset.spec)
}

fn resolve_option(
    option: &OptionResolution<'_>,
    settings: &mut provider::Settings,
) -> io::Result<()> {
    let mapped = option
        .fast_mapping
        .filter(|mapping| mapping.key == option.name);
    let override_fast = mapped.is_some() && option.fast.is_some();
    let explicit = if override_fast {
        match (option.fast, mapped) {
            (Some(true), Some(mapping)) => {
                let value = mapping.value.as_str();
                Some(value)
            }
            _ => None,
        }
    } else {
        option.explicit_pref
    };
    let fallback = if override_fast {
        None
    } else {
        option.default_val
    };
    let value = explicit.or(fallback);
    if let Some(chosen) = value {
        if !option.supported.iter().any(|item| item == chosen) {
            let suffix = if option.supported.is_empty() {
                ", remove this preference".to_owned()
            } else {
                let joined = option.supported.join(", ");
                format!(", expected one of: {joined}")
            };
            let reason = format!(
                "invalid {} {chosen} for {}{suffix}",
                option.name, option.spec_path
            );
            let error = io::Error::other(reason);
            return Err(error);
        }
        let mode = mapped
            .filter(|mapping| mapping.value == chosen)
            .map(|_mapping| "fast".to_owned());
        let source = if explicit.is_some() {
            "user"
        } else {
            "default"
        };
        let key = option.name.to_owned();
        let entry = provider::Setting {
            mode,
            source: source.to_owned(),
            value: chosen.to_owned(),
        };
        settings.insert(key, entry);
    }
    Ok(())
}

fn parse_preferences<'pref>(
    preferences: &'pref [Preference],
    spec: &ModelSpec,
    model_id: &str,
) -> io::Result<ParsedPreferences<'pref>> {
    let mut seen = BTreeSet::new();
    let mut parsed = ParsedPreferences {
        effort: None,
        fast: None,
        summary: None,
        tier: None,
        verbosity: None,
    };
    for pref in preferences {
        let key = preference_key(pref);
        if !seen.insert(key) {
            let reason = format!("duplicate preference: {key}");
            let error = io::Error::other(reason);
            return Err(error);
        }
        match pref {
            Preference::Effort(val) => {
                let text = val.as_str();
                parsed.effort = Some(text);
            }
            Preference::Fast(val) => parsed.fast = Some(*val),
            Preference::ReasoningSummary(val) => {
                let text = val.as_str();
                parsed.summary = Some(text);
            }
            Preference::Verbosity(val) => {
                let text = val.as_str();
                parsed.verbosity = Some(text);
            }
            Preference::ServiceTier(val) => {
                let text = val.as_str();
                parsed.tier = Some(text);
            }
        }
    }
    if parsed.fast == Some(true) && spec.fast.is_none() {
        let reason = format!(
            "Fast unavailable for {model_id}. Remove (fast #t) or choose a supported model."
        );
        let error = io::Error::other(reason);
        return Err(error);
    }
    if let (Some(_), Some(mapping)) = (parsed.fast, spec.fast.as_ref()) {
        let key = mapping.key.as_str();
        if seen.contains(key) {
            let reason = format!("Specify either fast or {key}, not both");
            let error = io::Error::other(reason);
            return Err(error);
        }
    }
    Ok(parsed)
}

fn split_spec(spec: &str) -> io::Result<(&str, &str, &str, Option<&str>)> {
    let (spec_path, inline_effort) = match spec.split_once(':') {
        Some((path_part, rest)) if !rest.contains(':') => (path_part, Some(rest)),
        Some(_) => {
            let error = io::Error::other("expected provider/model:level");
            return Err(error);
        }
        None => (spec, None),
    };
    let Some((provider_id, model_id)) = spec_path.split_once('/') else {
        let error = io::Error::other("expected provider/model:level");
        return Err(error);
    };
    if provider_id.is_empty() || model_id.is_empty() || model_id.contains('/') {
        let error = io::Error::other("expected provider/model:level");
        return Err(error);
    }
    Ok((spec_path, provider_id, model_id, inline_effort))
}

fn resolve_preset(catalog: &[ProviderCatalog], preset: &Preset) -> io::Result<Provider> {
    let (spec_path, provider_id, model_id, inline_effort) = split_spec(&preset.spec)?;
    let catalog_entry = find_provider(catalog, provider_id)?;
    let spec = find_model(catalog_entry, model_id)?;

    let capacity = preset.preferences.len() + 1;
    let mut preferences = Vec::with_capacity(capacity);
    if let Some(level) = inline_effort {
        let owned = level.to_owned();
        let entry = Preference::Effort(owned);
        preferences.push(entry);
    }
    let extra = preset.preferences.iter().cloned();
    preferences.extend(extra);
    let parsed = parse_preferences(&preferences, spec, model_id)?;

    let mut settings = provider::Settings::new();
    let options = [
        OptionResolution {
            default_val: spec.default_summary.as_deref(),
            explicit_pref: parsed.summary,
            fast: parsed.fast,
            fast_mapping: spec.fast.as_ref(),
            name: "reasoning-summary",
            spec_path,
            supported: &spec.summaries,
        },
        OptionResolution {
            default_val: spec.default_verbosity.as_deref(),
            explicit_pref: parsed.verbosity,
            fast: parsed.fast,
            fast_mapping: spec.fast.as_ref(),
            name: "verbosity",
            spec_path,
            supported: &spec.verbosities,
        },
        OptionResolution {
            default_val: spec.default_tier.as_deref(),
            explicit_pref: parsed.tier,
            fast: parsed.fast,
            fast_mapping: spec.fast.as_ref(),
            name: "service-tier",
            spec_path,
            supported: &spec.tiers,
        },
    ];
    for option in &options {
        resolve_option(option, &mut settings)?;
    }

    let default_effort = spec.default_effort.as_deref();
    let effort = parsed.effort.or(default_effort).ok_or_else(|| {
        let reason = format!("{spec_path} has no default effort, specify (effort \"level\")");
        io::Error::other(reason)
    })?;
    if !spec.levels.iter().any(|item| item == effort) {
        let levels = spec.levels.join(", ");
        let reason =
            format!("invalid reasoning effort {effort} for {spec_path}, expected one of: {levels}");
        let error = io::Error::other(reason);
        return Err(error);
    }

    let full_spec = format!("{spec_path}:{effort}");
    let mut provider = provider::preset(&full_spec).map_err(io::Error::other)?;
    let effort_source = if parsed.effort.is_some() {
        "user".to_owned()
    } else {
        "default".to_owned()
    };
    provider.effort_source = Some(effort_source);
    provider.settings = settings;
    provider.maximum.clone_from(&spec.maximum);
    provider.preset = format_preset(preset);
    let allowed = allowed_for_spec(spec);
    for (name, setting) in &provider.settings {
        require_setting(&allowed, &provider, name, &setting.value)?;
    }
    context_limit(provider_id, spec)?;
    Ok(provider)
}

fn allowed_for_spec(spec: &ModelSpec) -> AllowedSettings {
    let mut map = HashMap::new();
    let summaries_key = "reasoning-summary".to_owned();
    let verbosities_key = "verbosity".to_owned();
    let tiers_key = "service-tier".to_owned();
    let summaries = spec.summaries.clone();
    let verbosities = spec.verbosities.clone();
    let tiers = spec.tiers.clone();
    map.insert(summaries_key, summaries);
    map.insert(verbosities_key, verbosities);
    map.insert(tiers_key, tiers);
    AllowedSettings(map)
}

pub fn require_setting(
    allowed: &AllowedSettings,
    preset: &Provider,
    key: &str,
    value: &str,
) -> io::Result<()> {
    if allowed
        .0
        .get(key)
        .is_some_and(|values| values.iter().any(|item| item == value))
    {
        Ok(())
    } else {
        let reason = format!("invalid {key} {value} for {}/{}", preset.name, preset.model);
        let error = io::Error::other(reason);
        Err(error)
    }
}

fn context_limit(provider: &str, spec: &ModelSpec) -> io::Result<std::num::NonZeroU32> {
    spec.context
        .and_then(std::num::NonZeroU32::new)
        .ok_or_else(|| {
            let reason = format!(
                "{provider}/{} has no context window. Set context_limit in config.gleam.",
                spec.name
            );
            io::Error::other(reason)
        })
}

pub fn refresh_context(choice: &mut Choice, catalog: &[ProviderCatalog]) -> io::Result<()> {
    let preset = &choice.preset;
    let model = catalog
        .iter()
        .find(|entry| entry.id == preset.name)
        .and_then(|entry| entry.models.iter().find(|spec| spec.name == preset.model));
    if let Some(spec) = model {
        choice.details.context = context_limit(&preset.name, spec)?;
    }
    Ok(())
}

pub fn model_choice(catalog: &[ProviderCatalog], preset: Provider) -> io::Result<Choice> {
    let provider = find_provider(catalog, &preset.name)?;
    let spec = find_model(provider, &preset.model)?;
    let allowed = allowed_for_spec(spec);
    for (name, setting) in &preset.settings {
        require_setting(&allowed, &preset, name, &setting.value)?;
    }
    Ok(Choice {
        allowed,
        details: Details {
            cache_seconds: provider.cache_seconds,
            context: context_limit(&preset.name, spec)?,
            label: provider.label.clone(),
        },
        levels: spec.levels.clone(),
        preset,
        thinking: None,
    })
}

fn apply_cli_overrides(preset: &Preset, options: &config::Options) -> io::Result<Preset> {
    let mut next = if let Some(model) = &options.model {
        if options.effort.is_some() && model.contains(':') {
            let error = io::Error::other("Specify effort with --model or --effort, not both");
            return Err(error);
        }
        Preset {
            spec: model.clone(),
            preferences: Vec::new(),
        }
    } else {
        preset.clone()
    };
    if let Some(effort) = &options.effort {
        if let Some((base, _)) = next.spec.split_once(':') {
            next.spec = base.to_owned();
        }
        next.preferences
            .retain(|pref| !matches!(pref, Preference::Effort(_)));
        let level = effort.clone();
        let entry = Preference::Effort(level);
        next.preferences.push(entry);
    }
    if let Some(fast) = options.fast {
        next.preferences
            .retain(|pref| !matches!(pref, Preference::Fast(_)));
        let entry = Preference::Fast(fast);
        next.preferences.push(entry);
    }
    Ok(next)
}

#[must_use]
pub fn target(request: Option<&crate::requests::Record>) -> Target {
    let options = config::options();
    let Some(record) = request.filter(|_| options.model.is_none()) else {
        return Target::Configured;
    };
    let spec = format!("{}/{}", record.provider, record.model);
    let effort = match &options.effort {
        Some(level) => level,
        None => &record.thinking_level,
    };
    let fast = options.fast.or(record.fast);
    let mut preferences = vec![Preference::Effort(effort.clone())];
    if let Some(enabled) = fast {
        let mode = Preference::Fast(enabled);
        preferences.push(mode);
    }
    let preset = Preset { spec, preferences };
    Target::Saved { preset, fast }
}

pub fn conversation_choice(selection: &Prepared, target: &Target) -> io::Result<Choice> {
    let Target::Saved { preset, fast } = target else {
        let Some(overridden) = &selection.default_override else {
            let choice = selection.default.clone();
            return Ok(choice);
        };
        let mut provider = resolve_preset(&selection.catalog, overridden)?;
        provider.preset.clone_from(&selection.default.preset.preset);
        return model_choice(&selection.catalog, provider);
    };
    let provider = resolve_preset(&selection.catalog, preset).map_err(|error| {
        io::Error::other(format!(
            "Cannot restore saved model {}: {error}. Choose another model with --model.",
            preset.spec
        ))
    })?;
    let configured = selection.presets.iter().find(|candidate| {
        candidate.name == provider.name
            && candidate.model == provider.model
            && candidate.effort == provider.effort
            && fast.is_none_or(|enabled| provider::fast(candidate) == enabled)
    });
    let selected = match configured {
        Some(candidate) => candidate.clone(),
        None => provider,
    };
    model_choice(&selection.catalog, selected)
}

fn subagent_preset(preset: &Preset) -> Preset {
    let mut next = preset.clone();
    if !next
        .preferences
        .iter()
        .any(|pref| matches!(pref, Preference::Fast(_)))
    {
        let disabled = Preference::Fast(false);
        next.preferences.insert(0, disabled);
    }
    next
}

fn build_roles(
    catalog: &[ProviderCatalog],
    subagents: &[contract::Subagent],
    selected_role: Option<(&str, &config::Options)>,
) -> Result<roles::Roles, roles::Error> {
    roles::build(subagents, |name, preset| {
        let prepared = subagent_preset(preset);
        let effective = match selected_role {
            Some((key, options)) if key == name => apply_cli_overrides(&prepared, options)
                .map_err(|error| {
                    let reason = error.to_string();
                    roles::Error::Config(reason)
                })?,
            _ => prepared,
        };
        let provider = resolve_preset(catalog, &effective).map_err(|error| {
            let reason = error.to_string();
            roles::Error::Config(reason)
        })?;
        let context = find_provider(catalog, &provider.name)
            .and_then(|entry| find_model(entry, &provider.model))
            .and_then(|spec| context_limit(&provider.name, spec))
            .map_err(|error| {
                let reason = error.to_string();
                roles::Error::Config(reason)
            })?;
        Ok((provider, context))
    })
}

fn selected_strategy(
    settings: &contract::Settings,
    options: &config::Options,
) -> io::Result<edit::Strategy> {
    use clap::ValueEnum as _;
    if let Some(strategy) = options.edit_strategy {
        return Ok(strategy);
    }
    edit::Strategy::from_str(&settings.edit_strategy, false).map_err(|error| {
        let reason = format!("config.gleam: edit_strategy: {error}");
        io::Error::other(reason)
    })
}

fn run_profile(
    mut profile: instructions::Profile,
    options: &config::Options,
) -> io::Result<instructions::Profile> {
    if let Some(text) = &options.system_prompt {
        if text.trim().is_empty() {
            let error = io::Error::other("expected nonempty --system-prompt");
            return Err(error);
        }
        profile.prompt.clone_from(text);
    }
    if options.no_system_prompt {
        profile.prompt.clear();
    }
    if let Some(scope) = &options.load_agents_md {
        profile.agents_md = match scope.as_str() {
            "true" => Some(instructions::Scope::All),
            "false" => None,
            value => roles::scope_text(value).map_err(io::Error::other)?,
        };
    }
    if options.no_skills {
        profile.skills.discovery = skills::Discovery::Disabled;
    }
    if !options.skills.is_empty() {
        profile.skills.paths.clone_from(&options.skills);
    }
    if !options.exclude_skills.is_empty() {
        profile.skills.excluded.clone_from(&options.exclude_skills);
    }
    profile.skills.inject |= options.inject_skills;
    Ok(profile)
}

fn compute_bindings(
    settings: &contract::Settings,
    defaults: &contract::Settings,
) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();

    let pairs = [
        (settings.models != defaults.models, "models"),
        (
            settings.context_limit != defaults.context_limit,
            "context-limit",
        ),
        (
            settings.context_overrides != defaults.context_overrides,
            "context-overrides",
        ),
        (
            settings.edit_strategy != defaults.edit_strategy,
            "edit-strategy",
        ),
        (
            settings.request_retries != defaults.request_retries,
            "request-retries",
        ),
        (
            settings.response_timeout != defaults.response_timeout,
            "response-timeout",
        ),
        (
            settings.resume_after_limit != defaults.resume_after_limit,
            "resume-after-limit",
        ),
        (
            settings.reference_min_tokens != defaults.reference_min_tokens,
            "reference-min-tokens",
        ),
        (
            settings.refresh_min_tokens != defaults.refresh_min_tokens,
            "refresh-min-tokens",
        ),
        (settings.spinner != defaults.spinner, "spinner"),
        (
            settings.system_prompt != defaults.system_prompt,
            "system-prompt",
        ),
        (
            settings.load_agents_md != defaults.load_agents_md,
            "load-agents-md",
        ),
        (settings.load_skills != defaults.load_skills, "load-skills"),
        (settings.no_skills != defaults.no_skills, "no-skills"),
        (settings.skills != defaults.skills, "skills"),
        (
            settings.exclude_skills != defaults.exclude_skills,
            "exclude-skills",
        ),
        (
            settings.inject_skills != defaults.inject_skills,
            "inject-skills",
        ),
        (settings.role != defaults.role, "role"),
        (settings.subagents != defaults.subagents, "subagents"),
        (settings.mcp_servers != defaults.mcp_servers, "mcp-servers"),
    ];
    for (changed, key) in pairs {
        if changed {
            let owned = key.to_owned();
            keys.insert(owned);
        }
    }
    keys
}

fn assemble(
    settings: &contract::Settings,
    catalog: Vec<ProviderCatalog>,
    sources: Sources,
    options: &config::Options,
    bindings: BTreeSet<String>,
) -> io::Result<Prepared> {
    let config_role = settings.role.as_deref();
    let selected_role_name = options.role.as_deref().or(config_role);
    let (presets, active, default_override, role, all_roles) =
        if let Some(role_name) = selected_role_name {
            let selected_target = Some((role_name, options));
            let definitions = build_roles(&catalog, &settings.subagents, selected_target)
                .map_err(io::Error::other)?;
            let chosen = roles::select(&definitions, role_name).map_err(io::Error::other)?;
            let presets = vec![chosen.provider.clone()];
            let active = chosen.provider.clone();
            let selected = Some(chosen);
            let ready = Ok(definitions);
            (presets, active, None, selected, ready)
        } else {
            let all_roles = build_roles(&catalog, &settings.subagents, None);
            if let Some(model) = &options.model {
                let base = Preset {
                    spec: model.clone(),
                    preferences: Vec::new(),
                };
                let cli_preset = apply_cli_overrides(&base, options)?;
                let active = resolve_preset(&catalog, &cli_preset)?;
                (vec![active.clone()], active, None, None, all_roles)
            } else {
                let (first, rest) = settings
                    .models
                    .split_first()
                    .ok_or_else(|| io::Error::other("config.gleam: models must not be empty"))?;
                let active = resolve_preset(&catalog, first)?;
                let mut presets = vec![active.clone()];
                for entry in rest {
                    let resolved = resolve_preset(&catalog, entry)?;
                    presets.push(resolved);
                }
                let overrides = if options.effort.is_some() || options.fast.is_some() {
                    let preset = apply_cli_overrides(first, options)?;
                    Some(preset)
                } else {
                    None
                };
                (presets, active, overrides, None, all_roles)
            }
        };
    let default = model_choice(&catalog, active)?;
    let base_profile = match &role {
        Some(named) => named.profile.clone(),
        None => instructions::Profile {
            agents_md: roles::scope_from(&settings.load_agents_md),
            prompt: settings.system_prompt.clone(),
            skills: skills::Selection {
                discovery: roles::skill_discovery(&settings.load_skills, settings.no_skills),
                paths: settings.skills.clone(),
                excluded: settings.exclude_skills.clone(),
                inject: settings.inject_skills,
            },
        },
    };
    let profile = run_profile(base_profile, options)?;
    let edit_strategy = selected_strategy(settings, options)?;
    let seconds = u64::from(settings.response_timeout);
    let response_timeout = (settings.response_timeout != 0).then(|| Duration::from_secs(seconds));

    Ok(Prepared {
        bindings,
        catalog,
        default,
        default_override,
        edit_strategy,
        mcp_servers: settings.mcp_servers.clone(),
        presets,
        profile,
        request_retries: settings.request_retries,
        response_timeout,
        resume_after_limit: settings.resume_after_limit,
        reference_min_tokens: settings.reference_min_tokens,
        refresh_min_tokens: settings.refresh_min_tokens,
        role,
        roles: all_roles,
        sources,
        spinner: settings.spinner,
    })
}

pub fn parse_action(action: &str) -> io::Result<SelectionAction> {
    if let Some(rest) = action.strip_prefix("choose:") {
        let index = rest.parse::<usize>().map_err(|error| {
            let reason = format!("Unknown selection action: {action}: {error}");
            io::Error::other(reason)
        })?;
        let chosen = SelectionAction::ChoosePreset(index);
        return Ok(chosen);
    }
    match action {
        "preset" => Ok(SelectionAction::CyclePreset),
        "thinking-up" => Ok(SelectionAction::RaiseThinking),
        "thinking-down" => Ok(SelectionAction::LowerThinking),
        "fast" => Ok(SelectionAction::ToggleFast),
        "fast-usage" => Ok(SelectionAction::FastUsage),
        _ => {
            let reason = format!("Unknown selection action: {action}");
            let error = io::Error::other(reason);
            Err(error)
        }
    }
}

fn configured_preset(provider: &Provider) -> ConfiguredPreset {
    ConfiguredPreset {
        provider: provider.name.clone(),
        model: provider.model.clone(),
        effort: provider::thinking_text(&provider.effort).to_owned(),
        preset: provider.preset.clone(),
    }
}

pub async fn run_selection(
    mut session: Session,
    sources: &Sources,
    action: SelectionAction,
    presets: Vec<Provider>,
    catalog: Vec<ProviderCatalog>,
    pinned: Choice,
    idle: bool,
) -> io::Result<ModelChange> {
    let mut feature: Feature<ModelRequest, ModelReply> = contracts::load_with_imports(
        &mut session,
        &contract::MODELS,
        &sources.models,
        &sources.catalogs,
    )
    .await
    .map_err(io::Error::other)?;
    let configured = presets.iter().map(configured_preset).collect();
    let current = configured_preset(&pinned.preset);
    let thinking = pinned
        .thinking
        .as_ref()
        .map(|level| provider::thinking_text(level).to_owned());
    let request = ModelRequest::Select {
        action,
        presets: configured,
        current,
        thinking,
        catalog: catalog.clone(),
    };
    let ModelReply::Selected(outcome) = contracts::request(&mut feature, request)
        .await
        .map_err(io::Error::other)?
    else {
        let error = io::Error::other("models.gleam: expected SelectionOutcome");
        return Err(error);
    };
    validate_outcome(outcome, &presets, &catalog, pinned, idle)
}

fn validate_outcome(
    outcome: SelectionOutcome,
    presets: &[Provider],
    catalog: &[ProviderCatalog],
    mut pinned: Choice,
    idle: bool,
) -> io::Result<ModelChange> {
    match outcome {
        SelectionOutcome::SelectPreset(index) => {
            let preset = presets.get(index).cloned().ok_or_else(|| {
                io::Error::other("models.gleam: selection must be a configured preset")
            })?;
            let choice = model_choice(catalog, preset)?;
            Ok(ModelChange {
                choice,
                notice: None,
            })
        }
        SelectionOutcome::SelectThinking(level) => {
            let parsed = provider::thinking(&level).map_err(io::Error::other)?;
            if !pinned.levels.iter().any(|item| item == &level) {
                let allowed = pinned.levels.join(", ");
                let reason = format!(
                    "invalid reasoning effort {level} for {}/{}, expected one of: {allowed}",
                    pinned.preset.name, pinned.preset.model
                );
                let error = io::Error::other(reason);
                return Err(error);
            }
            pinned.thinking = Some(parsed);
            Ok(ModelChange {
                choice: pinned,
                notice: None,
            })
        }
        SelectionOutcome::ToggleSetting {
            key,
            value,
            on_notice,
            off_notice,
        } => {
            if !idle {
                let error = io::Error::other("Wait for the current turn to finish");
                return Err(error);
            }
            require_setting(&pinned.allowed, &pinned.preset, &key, &value)?;
            let options = &mut pinned.preset.settings;
            let notice = if options.get(&key).is_some_and(|item| item.value == value) {
                options.remove(&key);
                off_notice
            } else {
                let fast_mode = "fast".to_owned();
                let setting = provider::Setting {
                    mode: Some(fast_mode),
                    source: "override".to_owned(),
                    value,
                };
                options.insert(key, setting);
                on_notice
            };
            Ok(ModelChange {
                choice: pinned,
                notice: Some(notice),
            })
        }
        SelectionOutcome::RejectSelection(reason) => {
            let error = io::Error::other(reason);
            Err(error)
        }
    }
}

#[must_use]
pub fn available_models(catalog: &[ProviderCatalog]) -> String {
    catalog
        .iter()
        .flat_map(|provider| {
            provider
                .models
                .iter()
                .map(|model| format!("{}/{}", provider.id, model.name))
        })
        .collect::<Vec<_>>()
        .join("\n")
}
