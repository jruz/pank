use crate::{extensions::Extension, utils::output::Output};
use std::{fs, io, io::Write as _, path};

fn save(extension: Extension) -> io::Result<path::PathBuf> {
    let directory = pank::config::directory().map_err(io::Error::other)?;
    fs::create_dir_all(&directory)?;
    let path = directory.join(extension.file());
    let mut file = fs::File::create_new(&path)?;
    file.write_all(extension.source().as_bytes())?;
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
