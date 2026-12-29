use std::{
    collections::{BTreeMap, BTreeSet},
    env, ffi, io, path,
    sync::OnceLock,
};

pub const LISTENERS: &str = "listeners/";
pub const PROVIDERS: &str = "providers/";
static SOURCES: OnceLock<Sources> = OnceLock::new();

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
    pub files: BTreeMap<String, path::PathBuf>,
    pub options: Options,
}

#[must_use]
pub fn options() -> &'static Options {
    static EMPTY_OPTIONS: std::sync::LazyLock<Options> = std::sync::LazyLock::new(Options::default);
    SOURCES
        .get()
        .map_or(&EMPTY_OPTIONS, |sources| &sources.options)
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
    SOURCES.get()?.files.get(name).map(path::PathBuf::as_path)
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
            let file = files.as_path();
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
        let config = path::absolute(file)?;
        let selected = Some(config);
        return Ok(selected);
    }
    let root = directory().map_err(io::Error::other)?;
    let config = root.join("config.gleam");
    let discovered = Some(config);
    Ok(discovered)
}

pub fn selected_providers() -> impl Iterator<Item = (&'static str, &'static path::Path)> {
    SOURCES
        .get()
        .into_iter()
        .flat_map(|selected| &selected.files)
        .filter(|(name, _)| name.starts_with(PROVIDERS))
        .map(|(key, path)| (key.as_str(), path.as_path()))
}

pub fn provider_path(root: &path::Path, key: &str) -> path::PathBuf {
    match SOURCES.get().and_then(|sources| sources.files.get(key)) {
        Some(path) => path.clone(),
        None => root.join(key),
    }
}

pub async fn providers(directory: &path::Path) -> io::Result<BTreeSet<String>> {
    let root = directory.join(PROVIDERS);
    let discovered = listing(&root).await?;
    let parent = path::Path::new(PROVIDERS);
    let selected = selected_providers()
        .filter(|(key, _)| path::Path::new(key).parent() == Some(parent))
        .map(|(key, _)| key.to_owned());
    let names = discovered
        .into_iter()
        .map(|name| format!("{PROVIDERS}{name}"))
        .chain(selected)
        .collect();
    Ok(names)
}

#[must_use]
pub fn is_registration(key: &str) -> bool {
    let Some((_, file)) = key
        .strip_prefix(PROVIDERS)
        .and_then(|path| path.split_once('/'))
    else {
        return false;
    };
    matches!(file, "catalog.gleam" | "commands.gleam")
}

#[must_use]
pub fn bundled_registrations(file: &str) -> BTreeMap<String, String> {
    let data = include_str!(env!("PROVIDER_SOURCES"));
    let mut fields = data.split('\0');
    std::iter::from_fn(|| Some((fields.next()?, fields.next()?)))
        .filter(|(key, _)| path::Path::new(key).ends_with(file))
        .map(|(key, code)| (key.to_owned(), code.to_owned()))
        .collect()
}

pub async fn registrations(root: &path::Path, file: &str) -> io::Result<BTreeMap<String, String>> {
    let mut sources = bundled_registrations(file);
    let providers = root.join(PROVIDERS);
    if discover() && tokio::fs::try_exists(&providers).await? {
        let mut directories = tokio::fs::read_dir(providers).await?;
        while let Some(entry) = directories.next_entry().await? {
            if !entry.path().is_dir() {
                continue;
            }
            let name = entry.file_name().into_string().map_err(|name| {
                io::Error::other(format!("Non-UTF8 provider name: {}", name.display()))
            })?;
            let key = format!("{PROVIDERS}{name}/{file}");
            let path = root.join(&key);
            if gleam(&key).is_none()
                && let Some(code) = optional(&path).await?
            {
                sources.insert(key, code);
            }
        }
    }
    for (key, path) in selected_providers() {
        if is_registration(key) && path::Path::new(key).ends_with(file) {
            let code = crate::local_text::read(path).await?;
            let key = key.to_owned();
            sources.insert(key, code);
        }
    }
    Ok(sources)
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
        if path::Path::new(&name)
            .extension()
            .is_some_and(|kind| kind == "gleam")
        {
            names.insert(name);
        }
    }
    Ok(names)
}

#[must_use]
pub fn variable(name: &str) -> Option<path::PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(path::PathBuf::from)
}

pub async fn read_settings() -> io::Result<Option<String>> {
    if options().no_config {
        return Ok(None);
    }
    if let Some(file) = SOURCES
        .get()
        .and_then(|selected| selected.config.as_deref())
    {
        let text = crate::local_text::read(file).await.map_err(|error| {
            let reason = format!("{}: {error}", file.display());
            io::Error::other(reason)
        })?;
        let found = Some(text);
        return Ok(found);
    }
    let root = directory().map_err(io::Error::other)?;
    let path = root.join("config.gleam");
    optional(&path).await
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
    let directory = home()?.join(".config/pank");
    Ok(directory)
}

pub fn home() -> Result<path::PathBuf, env::VarError> {
    let root = env::var("HOME")?;
    let home = path::PathBuf::from(root);
    Ok(home)
}

#[must_use]
pub fn discover() -> bool {
    SOURCES.get().is_none_or(|sources| sources.discover)
}
