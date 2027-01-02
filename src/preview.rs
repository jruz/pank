use crate::{
    cli::Arguments,
    headless::{self, Error},
};
use pank::{config, extensions, instructions, provider, runtime};
use std::{io, path};

fn directory(args: &Arguments) -> Result<path::PathBuf, Error> {
    if let Some(dir) = &args.extensions_dir {
        let selected = dir.clone();
        Ok(selected)
    } else {
        let root = config::directory()?;
        Ok(root)
    }
}

pub async fn assignment(args: &Arguments, phase: pank::phase::Phase) -> Result<String, Error> {
    let dir = directory(args)?;
    let text = runtime::phase(&dir, phase).await?;
    Ok(text)
}

fn scope(profile: &instructions::Profile) -> String {
    match &profile.agents_md {
        None => "false".to_owned(),
        Some(instructions::Scope::All) => "true".to_owned(),
        Some(instructions::Scope::Project) => "project".to_owned(),
        Some(instructions::Scope::File(file)) => file.display().to_string(),
    }
}

fn report(
    settings: &extensions::Settings,
    profile: &instructions::Profile,
    snapshot: &instructions::Snapshot,
    tools: &serde_json::Value,
) -> io::Result<String> {
    let options = config::options();
    let named = extensions::role(settings);
    let active = extensions::active(settings);
    let model = format!("{}/{}", active.name, active.model);
    let effort = provider::thinking_text(&active.effort);
    let fast = provider::fast(&active);
    let bindings = extensions::bindings(settings)?;
    let origin = |key: &str| {
        if bindings.contains(key) {
            "config"
        } else {
            "bundled"
        }
    };
    let source = |overridden: bool, key: &str| {
        if overridden {
            "cli"
        } else if named.is_some() {
            "role"
        } else {
            origin(key)
        }
    };
    let model_override = options.model.is_some();
    let offered = tools
        .as_array()
        .ok_or_else(|| io::Error::other("expected tools"))?
        .iter()
        .filter_map(|tool| tool.get("name"))
        .collect::<Vec<_>>();
    let prompt = if profile.prompt.is_empty() {
        "disabled"
    } else {
        "enabled"
    };
    let result = serde_json::json!({
        "role": named.map(|role| &role.name), "model": model, "effort": effort, "fast": fast,
        "system-prompt": prompt, "append-system-prompt": options.append_system_prompt.len(),
        "load-agents-md": scope(profile), "tools": offered, "mcp": !options.no_mcp,
        "skills": snapshot.skills, "inject-skills": profile.skills.inject,
        "load-skills": profile.skills.discovery, "exclude-skills": profile.skills.excluded,
        "edit-strategy": extensions::edit_strategy(settings),
        "request-retries": extensions::request_retries(settings),
        "response-timeout": extensions::response_timeout(settings).map_or(0, |limit| limit.as_secs()),
        "resume-after-limit": extensions::resume_after_limit(settings),
        "reference-min-tokens": extensions::reference_min_tokens(settings),
        "refresh-min-tokens": extensions::refresh_min_tokens(settings),
        "sources": {
            "skills": source(!options.skills.is_empty(), "skills"),
            "load-skills": source(options.no_skills, if bindings.contains("no-skills") { "no-skills" } else { "load-skills" }),
            "exclude-skills": source(!options.exclude_skills.is_empty(), "exclude-skills"),
            "inject-skills": source(options.inject_skills, "inject-skills"),
            "role": if options.role.is_some() { "cli" } else { origin("role") },
            "edit-strategy": if options.edit_strategy.is_some() { "cli" } else { origin("edit-strategy") },
            "request-retries": origin("request-retries"),
            "response-timeout": origin("response-timeout"),
            "resume-after-limit": origin("resume-after-limit"),
            "reference-min-tokens": origin("reference-min-tokens"),
            "refresh-min-tokens": origin("refresh-min-tokens"),
            "model": source(model_override, "models"),
            "effort": source(model_override || options.effort.is_some(), "models"),
            "fast": source(model_override || options.fast.is_some(), "models"),
            "system-prompt": source(options.no_system_prompt || options.system_prompt.is_some(), "system-prompt"),
            "load-agents-md": source(options.load_agents_md.is_some(), "load-agents-md"),
            "tools": source(options.no_tools || !options.tools.is_empty() || !options.exclude_tools.is_empty(), "tools"),
            "mcp": if options.no_mcp { "cli" } else { origin("mcp-servers") }
        }
    });
    let text = result.to_string();
    Ok(text)
}

pub async fn run(args: &Arguments) -> Result<String, Error> {
    let dir = directory(args)?;
    let mut settings = headless::settings(&dir, None).await?;
    if args.list_models {
        let models = extensions::available_models(&mut settings)?;
        return Ok(models);
    }
    let profile = extensions::preview_profile(&settings)?;
    let policy_name = pank::modules::file(pank::modules::Extension::Instructions);
    let policy = dir.join(policy_name);
    let snapshot = instructions::load(&profile, &policy).await?;
    let path = dir.as_path();
    let directory = Some(path);
    let strategy = extensions::edit_strategy(&settings);
    let provider = extensions::active(&settings);
    let minimum = extensions::refresh_min_tokens(&settings);
    let mut engine = runtime::runtime(&provider, directory, strategy, minimum).await?;
    let roles = extensions::preview_roles(&mut settings)?;
    if !roles.is_empty() {
        let (sender, _receiver) = tokio::sync::mpsc::channel(1);
        let delegation = runtime::Delegation { roles, sender };
        runtime::delegate(&mut engine, delegation).await?;
    }
    let names = extensions::role(&settings).map(|named| &named.tools);
    let options = config::options();
    let restriction = pank::handoff::restriction(directory, &provider, false).await?;
    let unrestricted = restriction.is_none();
    runtime::select_tools(&mut engine, names, unrestricted, options).await?;
    if args.show_config {
        let tools = runtime::definitions(&engine);
        let text = report(&settings, &profile, &snapshot, tools)?;
        Ok(text)
    } else {
        let omitted = "[]".to_owned();
        let prompt = runtime::instructions(&mut engine, omitted, &snapshot.prompt).await?;
        Ok(prompt)
    }
}
