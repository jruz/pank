use std::{
    collections::{BTreeMap, BTreeSet},
    env, ffi, io, path,
    sync::OnceLock,
};

use crate::{diagnostics, overrides};
use steel::{
    SteelErr,
    steel_vm::{engine::Engine, register_fn::RegisterFn as _},
};
use tokio::sync::watch;

pub const LISTENERS: &str = "listeners/";
pub const PROVIDERS: &str = "providers/";
const EMPTY: BTreeMap<path::PathBuf, watch::Sender<Option<String>>> = BTreeMap::new();
static STATE: std::sync::Mutex<BTreeMap<path::PathBuf, watch::Sender<Option<String>>>> =
    std::sync::Mutex::new(EMPTY);
static SOURCES: OnceLock<Sources> = OnceLock::new();

#[derive(Clone, PartialEq, Eq)]
pub enum Script {
    Embedded(String),
    Local(path::PathBuf, String),
    Overridden(String),
    Override {
        bundled: String,
        file: path::PathBuf,
        text: String,
    },
}

#[derive(Debug, Default, clap::Args)]
pub struct Options {
    #[arg(long, value_name = "TEXT_OR_FILE")]
    pub append_system_prompt: Vec<String>,
    #[arg(long, value_enum, help = "Select the editing strategy for this run")]
    pub edit_strategy: Option<crate::edit::Strategy>,
    #[arg(long)]
    pub effort: Option<String>,
    #[arg(long, value_delimiter = ',', value_name = "NAME,...")]
    pub exclude_skills: Vec<String>,
    #[arg(
        long,
        value_delimiter = ',',
        value_name = "NAME,...",
        conflicts_with = "no_tools"
    )]
    pub exclude_tools: Vec<String>,
    #[arg(long, num_args = 0..=1, default_missing_value = "true")]
    pub fast: Option<bool>,
    #[arg(skip)]
    pub flags: crate::flags::Settings,
    #[arg(long, help = "Include selected SKILL.md text in the instructions")]
    pub inject_skills: bool,
    #[arg(long, value_name = "true|false|project|FILE")]
    pub load_agents_md: Option<String>,
    #[arg(long, value_name = "PROVIDER/ID[:EFFORT]")]
    pub model: Option<String>,
    #[arg(
        long,
        conflicts_with = "config",
        help = "Skip personal config.gleam without changing credentials"
    )]
    pub no_config: bool,
    #[arg(long, help = "Disable MCP servers and tools")]
    pub no_mcp: bool,
    #[arg(long, conflicts_with_all = ["continue_session", "reference", "resume", "session_id"], help = "Run without saving conversations")]
    pub no_session: bool,
    #[arg(long, help = "Skip skill discovery, retaining explicit selections")]
    pub no_skills: bool,
    #[arg(long)]
    pub no_system_prompt: bool,
    #[arg(long)]
    pub no_tools: bool,
    #[arg(skip)]
    pub prompt_files: crate::requests::Files,
    #[arg(long, help = "Run as a configured subagent")]
    pub role: Option<String>,
    #[arg(
        long,
        value_name = "DIR",
        help = "Store project conversations in this directory"
    )]
    pub session_dir: Option<path::PathBuf>,
    #[arg(
        long,
        value_name = "PATH",
        help = "Select a SKILL.md file or its directory (repeatable)"
    )]
    pub skills: Vec<String>,
    #[arg(long, value_name = "TEXT_OR_FILE", conflicts_with = "no_system_prompt")]
    pub system_prompt: Option<String>,
    #[arg(
        long,
        value_delimiter = ',',
        value_name = "NAME,...",
        conflicts_with = "no_tools"
    )]
    pub tools: Vec<String>,
}

pub struct Sources {
    pub config: Option<path::PathBuf>,
    pub discover: bool,
    pub files: BTreeMap<String, Vec<path::PathBuf>>,
    pub options: Options,
}

#[must_use]
pub fn options() -> &'static Options {
    static EMPTY_OPTIONS: std::sync::LazyLock<Options> = std::sync::LazyLock::new(Options::default);
    SOURCES
        .get()
        .map_or(&EMPTY_OPTIONS, |sources| &sources.options)
}

#[must_use]
pub fn embedded(text: &str) -> Script {
    let source = text.to_owned();
    Script::Embedded(source)
}

fn origin(script: &Script) -> Option<&path::Path> {
    match script {
        Script::Local(file, _) | Script::Override { file, .. } => Some(file),
        Script::Embedded(_) | Script::Overridden(_) => None,
    }
}

#[must_use]
pub fn changed(scripts: &[Script], working: &[Script]) -> Vec<String> {
    scripts
        .iter()
        .filter(|script| !working.contains(script))
        .filter_map(origin)
        .filter_map(path::Path::file_name)
        .map(|name| name.display().to_string())
        .collect()
}

#[must_use]
pub fn state(file: &path::Path) -> Option<String> {
    let absolute = match path::absolute(file) {
        Ok(absolute) => absolute,
        Err(error) => {
            tracing::error!(%error);
            return None;
        }
    };
    match STATE.lock() {
        Ok(states) => states.get(&absolute)?.borrow().clone(),
        Err(error) => {
            tracing::error!(%error);
            None
        }
    }
}

fn register_state(engine: &mut Engine, file: &path::Path) -> io::Result<()> {
    let path = file.to_owned();
    let mut states = STATE.lock().map_err(|error| {
        let reason = error.to_string();
        io::Error::other(reason)
    })?;
    let state = states
        .entry(path)
        .or_insert_with(|| watch::Sender::new(None));
    let read = state.clone();
    let write = state.clone();
    let reset = state.clone();
    drop(states);
    let flags = &options().flags;
    crate::flags::register(engine, flags);
    engine.register_fn("extension-state", move || read.borrow().clone());
    engine.register_fn("set-extension-state!", move |value: String| {
        let next = Some(value);
        write.send_replace(next)
    });
    engine.register_fn("reset-extension-state!", move || reset.send_replace(None));
    Ok(())
}

fn run_local(engine: &mut Engine, file: &path::Path, text: String) -> Result<(), SteelErr> {
    let path = file.to_owned();
    engine
        .compile_and_run_raw_program_with_path(text, path)
        .map(drop)
}

fn run_overridden(engine: &mut Engine, text: &str) -> Result<(), SteelErr> {
    let source = overrides::assignable(text)?;
    engine.run(source).map(drop)
}

fn run_override(
    engine: &mut Engine,
    bundled: &str,
    file: &path::Path,
    text: &str,
) -> Result<(), SteelErr> {
    let source = overrides::assigned(bundled, text)?;
    run_local(engine, file, source)
}

pub fn evaluate(engine: &mut Engine, script: Script) -> io::Result<()> {
    let (name, result) = match script {
        Script::Embedded(text) => (None, engine.run(text).map(drop)),
        Script::Local(file, text) => {
            let path = path::absolute(file)?;
            register_state(engine, &path)?;
            let name = path.file_name().map(ffi::OsStr::to_os_string);
            (name, run_local(engine, &path, text))
        }
        Script::Overridden(text) => (None, run_overridden(engine, &text)),
        Script::Override {
            bundled,
            file,
            text,
        } => {
            let path = path::absolute(file)?;
            register_state(engine, &path)?;
            let name = path.file_name().map(ffi::OsStr::to_os_string);
            (name, run_override(engine, &bundled, &path, &text))
        }
    };
    result.map_err(|error| {
        let extension = name.as_deref().and_then(ffi::OsStr::to_str);
        diagnostics::script("load", extension, &error);
        let reason = error.to_string();
        io::Error::other(reason)
    })?;
    Ok(())
}

pub fn configure(sources: Sources) -> io::Result<()> {
    if let Err(_duplicate) = SOURCES.set(sources) {
        let error = io::Error::other("Extension sources already configured");
        return Err(error);
    }
    Ok(())
}

#[must_use]
pub fn gleam(name: &str) -> Option<&'static path::Path> {
    SOURCES
        .get()?
        .files
        .get(name)?
        .last()
        .map(path::PathBuf::as_path)
}

#[must_use]
pub fn listener_id(name: &str) -> Option<&str> {
    let id = name.strip_suffix(".gleam")?;
    let mut bytes = id.bytes();
    let valid = bytes.next()?.is_ascii_lowercase()
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
    valid.then_some(id)
}

pub fn selected_listeners() -> impl Iterator<Item = (&'static str, &'static path::Path)> {
    SOURCES
        .get()
        .into_iter()
        .flat_map(|sources| &sources.files)
        .filter_map(|(key, files)| {
            let name = key.strip_prefix(LISTENERS)?;
            let id = listener_id(name)?;
            let file = files.last()?.as_path();
            Some((id, file))
        })
}

async fn listener_files(root: &path::Path) -> io::Result<BTreeMap<String, path::PathBuf>> {
    let mut files = BTreeMap::new();
    let directory = root.join(LISTENERS);
    if !discover() || !tokio::fs::try_exists(&directory).await? {
        return Ok(files);
    }
    let mut entries = tokio::fs::read_dir(directory).await?;
    while let Some(entry) = entries.next_entry().await? {
        let name = entry.file_name();
        if let Some(id) = name.to_str().and_then(listener_id) {
            let key = id.to_owned();
            let file = entry.path();
            files.insert(key, file);
        }
    }
    Ok(files)
}

pub async fn listeners(root: &path::Path) -> io::Result<BTreeMap<String, path::PathBuf>> {
    let mut files = listener_files(root).await?;
    let selected = selected_listeners().map(|(id, file)| (id.to_owned(), file.to_owned()));
    files.extend(selected);
    let mut listeners = BTreeMap::new();
    for (id, file) in files {
        match tokio::fs::metadata(&file).await {
            Ok(metadata) if metadata.is_file() => {
                listeners.insert(id, file);
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                tracing::debug!(%error, %id);
            }
            Err(error) => return Err(error),
        }
    }
    Ok(listeners)
}

pub fn settings_path() -> io::Result<Option<path::PathBuf>> {
    if options().no_config {
        return Ok(None);
    }
    if let Some(file) = SOURCES
        .get()
        .and_then(|selected| selected.config.as_deref())
    {
        if file
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("scm"))
        {
            let error = io::Error::other("Replace config.scm with config.gleam");
            return Err(error);
        }
        let config = path::absolute(file)?;
        let selected = Some(config);
        return Ok(selected);
    }
    let root = directory().map_err(io::Error::other)?;
    let config = root.join("config.gleam");
    let discovered = Some(config);
    Ok(discovered)
}

pub fn selected() -> io::Result<Vec<path::PathBuf>> {
    let mut paths = Vec::new();
    let sources = SOURCES.get();
    if let Some(config) = settings_path()? {
        paths.push(config);
    }
    for file in sources
        .into_iter()
        .flat_map(|selected| selected.files.values().flatten())
    {
        if file.extension().is_some_and(|ext| ext == "gleam") {
            continue;
        }
        let explicit = path::absolute(file)?;
        paths.push(explicit);
    }
    Ok(paths)
}

fn explicit(provider: bool) -> impl Iterator<Item = String> {
    SOURCES
        .get()
        .into_iter()
        .flat_map(|selected| selected.files.keys())
        .filter(|name| {
            path::Path::new(name)
                .extension()
                .is_none_or(|ext| ext != "gleam")
        })
        .filter(move |name| name.starts_with(PROVIDERS) == provider)
        .cloned()
}

pub fn check_migration(name: &str) -> io::Result<()> {
    if let Some(stem) = name.strip_suffix(".scm") {
        let module = stem.trim_end_matches("-dispatch");
        if matches!(module, "exa" | "woodpecker" | "messenger") {
            let reason = format!("Replace {name} with listeners/{module}.gleam");
            let error = io::Error::other(reason);
            return Err(error);
        }
    }
    if let Some(stem) = name.strip_suffix(".scm")
        && matches!(
            stem,
            "tools"
                | "agent"
                | "mcp"
                | "tool-dispatch"
                | "mcp-dispatch"
                | "statusline"
                | "layout"
                | "theme"
                | "facts"
                | "interface"
                | "measurements"
                | "input"
                | "instructions"
                | "lifecycle"
                | "mouse"
                | "keybindings"
                | "conversation"
                | "messages"
                | "activityline"
                | "tool-view"
                | "stop"
                | "config"
                | "models"
                | "accounts"
                | "accounts-dispatch"
        )
    {
        let reason = match stem {
            "measurements" => "Remove measurements.scm; ui-snapshot is provided by Pank".to_owned(),
            "accounts-dispatch" => {
                "Remove accounts-dispatch.scm; accounts.gleam is managed by Pank".to_owned()
            }
            "tool-view" => format!("Replace {name} with tool_view.gleam"),
            _ => format!("Replace {name} with {stem}.gleam"),
        };
        let error = io::Error::other(reason);
        return Err(error);
    }
    Ok(())
}

pub async fn names(directory: &path::Path) -> io::Result<BTreeSet<String>> {
    let mut names = listing(directory).await?;
    let selected = explicit(false);
    names.extend(selected);
    for name in &names {
        check_migration(name)?;
    }
    Ok(names)
}

pub fn provider_path(root: &path::Path, key: &str) -> path::PathBuf {
    match SOURCES
        .get()
        .and_then(|sources| sources.files.get(key))
        .and_then(|paths| paths.last())
    {
        Some(path) => path.clone(),
        None => root.join(key),
    }
}

pub async fn providers(directory: &path::Path) -> io::Result<BTreeSet<String>> {
    let root = directory.join(PROVIDERS);
    let discovered = listing(&root).await?;
    if let Some(old) = discovered.iter().find(|name| {
        path::Path::new(name)
            .extension()
            .is_some_and(|kind| kind == "scm")
    }) {
        let reason = format!(
            "Replace providers/{old} with providers/{}.gleam",
            old.trim_end_matches(".scm")
        );
        let error = io::Error::other(reason);
        return Err(error);
    }
    let selected = explicit(true);
    let names = discovered
        .into_iter()
        .map(|name| format!("{PROVIDERS}{name}"))
        .chain(selected)
        .collect();
    Ok(names)
}

async fn listing(directory: &path::Path) -> io::Result<BTreeSet<String>> {
    let sources = SOURCES.get();
    let mut names = BTreeSet::new();
    if sources.is_some_and(|selected| !selected.discover)
        || !tokio::fs::try_exists(directory).await?
    {
        return Ok(names);
    }
    let mut entries = tokio::fs::read_dir(directory).await?;
    while let Some(entry) = entries.next_entry().await? {
        let name = entry.file_name().into_string().map_err(|name| {
            let reason = format!("Non-UTF8 extension name: {}", name.display());
            io::Error::other(reason)
        })?;
        if path::Path::new(&name).extension().is_some_and(|kind| {
            kind == "scm" || (directory.ends_with("providers") && kind == "gleam")
        }) {
            names.insert(name);
        }
    }
    Ok(names)
}

fn calls_host(source: &str) -> bool {
    source
        .split('(')
        .filter_map(|form| form.split_whitespace().next())
        .any(|name| matches!(name, "on" | "register-request-tool" | "register-tool"))
}

#[must_use]
pub fn registers(scripts: &[Script]) -> bool {
    scripts.iter().any(|script| match script {
        Script::Embedded(text)
        | Script::Local(_, text)
        | Script::Overridden(text)
        | Script::Override { text, .. } => calls_host(text),
    })
}

#[must_use]
pub fn variable(name: &str) -> Option<path::PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(path::PathBuf::from)
}

async fn required(path: &path::Path) -> io::Result<Script> {
    let file = path.to_owned();
    let text = crate::local_text::read(path).await.map_err(|error| {
        let reason = format!("{}: {error}", path.display());
        io::Error::other(reason)
    })?;
    let script = Script::Local(file, text);
    Ok(script)
}

#[must_use]
pub fn layers(bundled: &str, local: Vec<Script>) -> Vec<Script> {
    let repeated = matches!(local.first(), Some(Script::Local(_, first)) if first == bundled);
    let skip = usize::from(repeated);
    let overrides = local
        .into_iter()
        .skip(skip)
        .map(|script| {
            let Script::Local(file, text) = script else {
                return script;
            };
            Script::Override {
                bundled: bundled.to_owned(),
                file,
                text,
            }
        })
        .collect::<Vec<_>>();
    if overrides.is_empty() {
        return vec![embedded(bundled)];
    }
    let text = bundled.to_owned();
    let base = Script::Overridden(text);
    [vec![base], overrides].concat()
}

pub async fn read_settings() -> io::Result<Option<String>> {
    if options().no_config {
        return Ok(None);
    }
    if let Some(file) = SOURCES
        .get()
        .and_then(|selected| selected.config.as_deref())
    {
        if file
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("scm"))
        {
            let error = io::Error::other("Replace config.scm with config.gleam");
            return Err(error);
        }
        let text = crate::local_text::read(file).await.map_err(|error| {
            let reason = format!("{}: {error}", file.display());
            io::Error::other(reason)
        })?;
        let found = Some(text);
        return Ok(found);
    }
    let root = directory().map_err(io::Error::other)?;
    let path = root.join("config.gleam");
    if let Some(text) = optional(&path).await? {
        let found = Some(text);
        return Ok(found);
    }
    let legacy = root.join("config.scm");
    if tokio::fs::try_exists(&legacy).await? {
        let error = io::Error::other("Replace config.scm with config.gleam");
        return Err(error);
    }
    Ok(None)
}

pub async fn source(path: &path::Path, name: &str) -> io::Result<Vec<Script>> {
    let mut scripts = Vec::new();
    let settings = SOURCES.get();
    if settings.is_none_or(|selected| selected.discover) {
        let base = discovered(path).await?;
        scripts.extend(base);
    }
    if let Some(selected) = settings
        && let Some(files) = selected.files.get(name)
    {
        for file in files {
            let script = required(file).await?;
            scripts.push(script);
        }
    }
    Ok(scripts)
}

async fn discovered(path: &path::Path) -> io::Result<Option<Script>> {
    let text = optional(path).await?;
    let script = text.map(|source| {
        let file = path.to_owned();
        Script::Local(file, source)
    });
    Ok(script)
}

pub async fn optional(path: &path::Path) -> io::Result<Option<String>> {
    match crate::local_text::read(path).await {
        Ok(text) => {
            let found = Some(text);
            Ok(found)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            tracing::trace!(%error);
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

pub fn project() -> std::io::Result<String> {
    match env::var("PANK_PROJECT") {
        Ok(value) if !value.is_empty() => Ok(value),
        Ok(_) | Err(env::VarError::NotPresent) => {
            let directory = env::current_dir()?;
            directory.into_os_string().into_string().map_err(|path| {
                std::io::Error::other(format!("Non-UTF8 project path: {}", path.display()))
            })
        }
        Err(error) => {
            let failure = std::io::Error::other(error);
            Err(failure)
        }
    }
}

#[must_use]
pub fn herdr() -> bool {
    env::var_os("HC_TERMINAL_ID").is_some()
}

#[must_use]
pub fn secret(variable: &str) -> Option<ffi::OsString> {
    env::var_os(variable)
}

pub fn credentials() -> Result<path::PathBuf, env::VarError> {
    let file = directory()?.join("auth.json");
    Ok(file)
}

pub fn catalogs() -> Result<path::PathBuf, env::VarError> {
    let folder = directory()?.join("models");
    Ok(folder)
}

pub fn catalog(provider: &str) -> Result<path::PathBuf, env::VarError> {
    let file = catalogs()?.join(format!("{provider}.json"));
    Ok(file)
}

pub fn directory() -> Result<path::PathBuf, env::VarError> {
    if let Some(config) = variable("PANK_CONFIG_DIR") {
        return Ok(config);
    }
    let home = env::var("HOME")?;
    let directory = path::PathBuf::from(home).join(".config/pank");
    Ok(directory)
}

pub fn instruction_roots() -> Result<(path::PathBuf, path::PathBuf), env::VarError> {
    let root = env::var("HOME")?;
    let home = path::PathBuf::from(root);
    let codex = match env::var_os("CODEX_HOME") {
        Some(value) if !value.is_empty() => path::PathBuf::from(value),
        _ => home.join(".codex"),
    };
    Ok((home, codex))
}

#[must_use]
pub fn discover() -> bool {
    SOURCES.get().is_none_or(|sources| sources.discover)
}
