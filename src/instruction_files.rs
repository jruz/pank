use crate::{
    config, gleam_session,
    local_text::read,
    modules::{self, Extension},
};
use pank_gleam::contracts::{
    self,
    instructions::{INSTRUCTIONS, Reply, Request},
};
use std::{io, path::Path};
use tokio::fs;

async fn policy_source(policy: &Path) -> io::Result<String> {
    let name = modules::file(Extension::Instructions);
    if let Some(path) = config::gleam(name) {
        return read(path).await;
    }
    if config::discover() {
        let candidate = policy.with_file_name(name);
        if let Some(text) = config::optional(&candidate).await? {
            return Ok(text);
        }
    }
    let bundled = modules::source(Extension::Instructions).to_owned();
    Ok(bundled)
}

pub async fn evaluate(policy: &Path, request: Request) -> Result<Reply, String> {
    let code = policy_source(policy)
        .await
        .map_err(|error| error.to_string())?;
    let worker = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut session = gleam_session::shared(&worker);
    let mut feature = contracts::load(&mut session, &INSTRUCTIONS, &code)
        .await
        .map_err(|error| error.to_string())?;
    contracts::request(&mut feature, request)
        .await
        .map_err(|error| error.to_string())
}

pub async fn ancestors<'cwd>(home: &Path, cwd: &'cwd Path) -> Result<Vec<&'cwd Path>, io::Error> {
    // Never inherit instructions from shared ancestors like /tmp or /.
    let mut ancestors = Vec::new();
    let mut bounded = cwd.starts_with(home);
    for dir in cwd.ancestors() {
        if dir == home || dir.parent().is_none() {
            break;
        }
        ancestors.push(dir);
        let marker = dir.join(".git");
        if !bounded
            && fs::try_exists(&marker).await.map_err(|error| {
                let kind = error.kind();
                let message = format!("{}: {error}", marker.display());
                io::Error::new(kind, message)
            })?
        {
            bounded = true;
            break;
        }
    }
    if !bounded {
        ancestors.truncate(1);
    }
    Ok(ancestors)
}
