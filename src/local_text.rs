use std::{fs, io, os::unix::fs::OpenOptionsExt as _, path::Path};

pub async fn read(path: &Path) -> io::Result<String> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_NONBLOCK | nix::libc::O_NOCTTY)
            .open(path)?;
        if !file.metadata()?.is_file() {
            let error = io::Error::other("Expected a regular file");
            return Err(error);
        }
        io::read_to_string(file)
    })
    .await
    .map_err(io::Error::other)?
}
