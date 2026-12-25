use crate::{auth, config};
use std::{env, fs, io};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Cannot locate saved models")]
    Home(#[from] env::VarError),
    #[error("Cannot access saved models: {0}")]
    Io(#[from] io::Error),
    #[error("Cannot save {0} models")]
    Save(String),
}

pub fn read(provider: &str) -> Result<Option<String>, Error> {
    let file = config::catalog(provider)?;
    match fs::read_to_string(file) {
        Ok(models) => {
            let saved = Some(models);
            Ok(saved)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            tracing::trace!(%error);
            Ok(None)
        }
        Err(error) => {
            let failure = Error::Io(error);
            Err(failure)
        }
    }
}

pub fn save(provider: &str, models: &str) -> Result<(), Error> {
    let directory = config::catalogs()?;
    fs::create_dir_all(directory)?;
    let file = config::catalog(provider)?;
    let bytes = models.as_bytes();
    auth::persist_bytes(&file, bytes).map_err(|error| {
        tracing::error!(%error);
        let name = provider.to_owned();
        Error::Save(name)
    })
}
