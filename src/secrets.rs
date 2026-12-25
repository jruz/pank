use crate::{auth, config};
use std::{collections::BTreeMap, env, io};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Expected keys.json to map names to keys")]
    Content(#[from] auth::Error),
    #[error("Cannot locate keys.json")]
    Home(#[from] env::VarError),
    #[error("Cannot read keys.json")]
    Io(#[from] io::Error),
    #[error("{0} is not valid text")]
    Text(String),
}

fn exported(variable: &str) -> Result<Option<String>, Error> {
    let Some(value) = config::secret(variable) else {
        return Ok(None);
    };
    let text = value.to_str().ok_or_else(|| {
        let name = variable.to_owned();
        Error::Text(name)
    })?;
    let filled = (!text.trim().is_empty()).then(|| text.to_owned());
    Ok(filled)
}

async fn saved(variable: &str) -> Result<Option<String>, Error> {
    let file = config::keys()?;
    let data = match tokio::fs::read(file).await {
        Ok(data) => data,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            tracing::trace!(%error);
            return Ok(None);
        }
        Err(error) => {
            let failure = Error::Io(error);
            return Err(failure);
        }
    };
    let mut keys: BTreeMap<String, String> = auth::decode_json(&data)?;
    let key = keys.remove(variable).filter(|text| !text.trim().is_empty());
    Ok(key)
}

pub async fn find(variable: &str) -> Result<Option<String>, Error> {
    if let Some(value) = exported(variable)? {
        let key = Some(value);
        return Ok(key);
    }
    saved(variable).await
}
