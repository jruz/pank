use std::{env, path};

pub fn project() -> Result<String, env::VarError> {
    env::var("PANK_PROJECT")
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
