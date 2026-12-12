use crate::{
    extensions::{self, Extension},
    utils::output::Output,
};
use std::{fs, io, io::Write as _, path};

fn save(extension: Extension) -> io::Result<path::PathBuf> {
    let directory = pank::config::directory().map_err(io::Error::other)?;
    fs::create_dir_all(&directory)?;
    let name = extensions::file(extension);
    let path = directory.join(name);
    let mut file = fs::File::create_new(&path)?;
    let bytes = extensions::source(extension).as_bytes();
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
