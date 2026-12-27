use std::{io, path::Path};
use tokio::{fs, io::AsyncReadExt as _};

pub const LIMIT: usize = 0x0001_0000;

pub async fn read(path: &Path) -> io::Result<String> {
    let metadata = fs::metadata(path).await?;
    if !metadata.is_file() {
        let error = io::Error::other("expected a regular file");
        return Err(error);
    }
    let mut text = String::new();
    let file = fs::File::open(path).await?;
    let bound = u64::try_from(LIMIT + 1).map_err(io::Error::other)?;
    file.take(bound).read_to_string(&mut text).await?;
    Ok(text)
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
