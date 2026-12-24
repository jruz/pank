use crate::utils::output::Output;
use pank::modules::{self, Extension};
use std::{fs, io, io::Write as _, path};

fn save(extension: Extension) -> io::Result<path::PathBuf> {
    let directory = pank::config::directory().map_err(io::Error::other)?;
    let name = modules::file(extension);
    let path = directory.join(name);
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing extension directory"))?;
    fs::create_dir_all(parent)?;
    let mut file = fs::File::create_new(&path)?;
    let bytes = modules::source(extension).as_bytes();
    file.write_all(bytes)?;
    Ok(path)
}

pub fn run(extension: Extension) -> Output {
    match save(extension) {
        Ok(path) => Output {
            success: true,
            text: format!("Created {}\n", path.display()),
        },
        Err(error) => Output {
            success: false,
            text: format!("Cannot eject extension: {error}\n"),
        },
    }
}
