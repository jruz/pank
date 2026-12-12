use std::{env, path};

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
