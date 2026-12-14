use std::{collections::BTreeMap, env, io, path, sync::OnceLock};

static SOURCES: OnceLock<Sources> = OnceLock::new();

pub struct Sources {
    pub config: Option<path::PathBuf>,
    pub discover: bool,
    pub files: BTreeMap<&'static str, Vec<path::PathBuf>>,
}

pub fn configure(sources: Sources) -> io::Result<()> {
    if let Err(_duplicate) = SOURCES.set(sources) {
        let error = io::Error::other("Extension sources already configured");
        return Err(error);
    }
    Ok(())
}

#[must_use]
pub fn variable(name: &str) -> Option<path::PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(path::PathBuf::from)
}

async fn required(path: &path::Path) -> io::Result<String> {
    tokio::fs::read_to_string(path).await.map_err(|error| {
        let reason = format!("{}: {error}", path.display());
        io::Error::other(reason)
    })
}

pub fn overrides(scripts: Vec<String>, bundled: &str) -> impl Iterator<Item = String> {
    let repeated = scripts.first().is_some_and(|first| first == bundled);
    let skip = usize::from(repeated);
    scripts.into_iter().skip(skip)
}

pub async fn source(path: &path::Path) -> io::Result<Vec<String>> {
    let name = path.file_name().and_then(std::ffi::OsStr::to_str);
    let mut scripts = Vec::new();
    let settings = SOURCES.get();
    if name == Some("config.scm") {
        if let Some(file) = settings.and_then(|selected| selected.config.as_deref()) {
            let config = required(file).await?;
            scripts.push(config);
        } else {
            let base = discovered(path).await?;
            scripts.extend(base);
        }
        return Ok(scripts);
    }
    if settings.is_none_or(|selected| selected.discover) {
        let base = discovered(path).await?;
        scripts.extend(base);
    }
    if let Some(selected) = settings
        && let Some(key) = name
        && let Some(files) = selected.files.get(key)
    {
        for file in files {
            let script = required(file).await?;
            scripts.push(script);
        }
    }
    Ok(scripts)
}

async fn discovered(path: &path::Path) -> io::Result<Option<String>> {
    match tokio::fs::read_to_string(path).await {
        Ok(text) => {
            let observed = Some(text);
            Ok(observed)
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

pub fn api_key() -> Result<String, env::VarError> {
    env::var("OPENAI_API_KEY")
}

pub fn credentials() -> Result<path::PathBuf, env::VarError> {
    let file = directory()?.join("auth.json");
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
