use std::{
    fs,
    io::{self, Read as _},
    os::unix::fs::OpenOptionsExt as _,
    path::Path,
};

pub async fn bounded(path: &Path, limit: u64) -> io::Result<Option<String>> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let source = fs::OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_NONBLOCK | nix::libc::O_NOCTTY | nix::libc::O_NOFOLLOW)
            .open(path);
        let file = match source {
            Ok(file) => file,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
                ) || error.raw_os_error() == Some(nix::libc::ELOOP) =>
            {
                tracing::debug!(%error, "Optional file unavailable");
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() > limit {
            return Ok(None);
        }
        let probe = limit.saturating_add(1);
        let mut reader = file.take(probe);
        let content = io::read_to_string(&mut reader)?;
        let complete = (reader.limit() > 0).then_some(content);
        Ok(complete)
    })
    .await
    .map_err(io::Error::other)?
}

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
