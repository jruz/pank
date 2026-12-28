use std::{collections::BTreeMap, fs::File, io, os::unix::fs::FileExt as _, sync::Arc};

const BLOCK: usize = 16 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Integer(#[from] std::num::TryFromIntError),
    #[error("Reading retained output: {0}")]
    Io(#[from] io::Error),
    #[error("Output unavailable. Expected job://ID or job://ID/COMMAND")]
    Missing,
    #[error(transparent)]
    Number(#[from] std::num::ParseIntError),
    #[error(transparent)]
    Pattern(#[from] regex::Error),
    #[error("Invalid line range or continuation cursor")]
    Range,
    #[error(transparent)]
    Task(#[from] tokio::task::JoinError),
}

#[derive(Clone, Default)]
pub struct Log {
    bytes: usize,
    complete: usize,
    ended: bool,
    file: Option<Arc<File>>,
    gap: String,
    lines: usize,
}

pub type Archive = BTreeMap<u64, BTreeMap<usize, Log>>;

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub line: usize,
    pub offset: usize,
}

pub struct Fragment<'block> {
    pub next: Position,
    pub position: Position,
    pub text: &'block str,
}

pub async fn spool() -> Result<(Arc<File>, tokio::fs::File), io::Error> {
    let file = tokio::task::spawn_blocking(tempfile::tempfile).await??;
    let writer = file.try_clone()?;
    Ok((Arc::new(file), tokio::fs::File::from_std(writer)))
}

pub fn publish(log: &mut Log, file: &Arc<File>, bytes: &[u8]) {
    log.file.get_or_insert_with(|| Arc::clone(file));
    if let Some(last) = bytes.iter().rposition(|byte| *byte == b'\n') {
        log.complete = log.bytes + last + 1;
        log.lines += bytes.split(|byte| *byte == b'\n').count() - 1;
    }
    log.bytes += bytes.len();
}

pub fn end(log: &mut Log, interrupted: bool) {
    log.ended = true;
    if interrupted {
        log.gap
            .push_str(" [capture interrupted; final bytes may be missing]\n");
    }
}

pub fn gap(log: &Log) -> &str {
    &log.gap
}

pub fn reference(path: &str) -> Result<(u64, Option<usize>), Error> {
    let raw = path.strip_prefix("job://").ok_or(Error::Missing)?;
    let (job, command) = match raw.split_once('/') {
        Some((job, number)) => {
            let index = number.parse::<usize>()?;
            let zero = index.checked_sub(1).ok_or(Error::Missing)?;
            (job, Some(zero))
        }
        None => (raw, None),
    };
    let id = job.parse()?;
    Ok((id, command))
}

pub fn lines(log: &Log, live: bool) -> usize {
    log.lines + usize::from((live || log.ended) && log.complete < log.bytes)
}

pub async fn prefix(log: Log) -> Result<(String, bool), Error> {
    const LIMIT: usize = 1024 * 1024;
    tokio::task::spawn_blocking(move || {
        let size = log.bytes.min(LIMIT);
        let more = size < log.bytes;
        let (mut text, _) = read_fragment(&log, 0, size, more)?;
        let truncated = more || text.len() > LIMIT;
        let boundary = text.floor_char_boundary(LIMIT);
        text.truncate(boundary);
        Ok((text, truncated))
    })
    .await?
}

pub async fn live(log: Log, offset: usize) -> Result<(String, usize), Error> {
    tokio::task::spawn_blocking(move || read_fragment(&log, offset, log.bytes, !log.ended)).await?
}

fn read_fragment(
    log: &Log,
    offset: usize,
    limit: usize,
    more: bool,
) -> Result<(String, usize), Error> {
    let mut bytes = vec![0; limit.checked_sub(offset).ok_or(Error::Range)?];
    if let Some(file) = &log.file {
        let address = u64::try_from(offset)?;
        file.read_exact_at(&mut bytes, address)?;
    }
    let end = fragment_end(&bytes, more);
    let raw = bytes.get(..end).ok_or(Error::Range)?;
    let text = String::from_utf8_lossy(raw).into_owned();
    Ok((text, offset + end))
}

fn fragment_end(bytes: &[u8], more: bool) -> usize {
    if !more {
        return bytes.len();
    }

    let trailing = bytes
        .iter()
        .rev()
        .take(4)
        .position(|byte| byte & 0xc0 != 0x80);
    if let Some(count) = trailing {
        let last = bytes.len() - count - 1;
        if let Some(Err(error)) = bytes.get(last..).map(str::from_utf8)
            && error.error_len().is_none()
        {
            return last;
        }
    }
    bytes.len()
}

pub fn scan<Visit>(log: &Log, live: bool, mut visit: Visit) -> Result<(), Error>
where
    Visit: FnMut(Fragment<'_>) -> bool,
{
    let limit = if live || log.ended {
        log.bytes
    } else {
        log.complete
    };
    let mut block = vec![0; BLOCK];
    let mut start = 0;
    let mut position = Position::default();
    'blocks: while start < limit {
        let file = log.file.as_ref().ok_or(Error::Missing)?;
        let size = BLOCK.min(limit - start);
        let bytes = block.get_mut(..size).ok_or(Error::Range)?;
        let address = u64::try_from(start)?;
        file.read_exact_at(bytes, address)?;
        let more = start + size < limit;
        let newline = bytes.iter().rposition(|byte| *byte == b'\n');
        let end = match (more, newline) {
            (true, Some(last)) => last + 1,
            _ => fragment_end(bytes, more),
        };
        let raw = bytes.get(..end).ok_or(Error::Range)?;
        for part in raw.split_inclusive(|byte| *byte == b'\n') {
            start += part.len();
            let next = if part.ends_with(b"\n") || start == limit {
                Position {
                    line: position.line + 1,
                    offset: 0,
                }
            } else {
                Position {
                    line: position.line,
                    offset: position.offset + part.len(),
                }
            };
            let text = String::from_utf8_lossy(part);
            let piece = Fragment {
                position,
                next,
                text: &text,
            };
            if !visit(piece) {
                break 'blocks;
            }
            position = next;
        }
    }
    Ok(())
}
