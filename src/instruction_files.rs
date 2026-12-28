use std::{io, path::Path};
use tokio::fs;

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
