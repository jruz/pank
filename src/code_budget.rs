use crate::{command_output, jobs};
use std::time::Duration;

const INLINE_BYTES: usize = 0x0001_0000;

#[derive(Clone, Copy, Debug)]
pub struct Preview(usize);

pub fn preview(bytes: Option<usize>) -> Result<Preview, &'static str> {
    let size = match bytes {
        None => INLINE_BYTES,
        Some(size @ 128..=INLINE_BYTES) => size,
        Some(_) => return Err("max_output_bytes must be between 128 and 65536"),
    };
    let budget = Preview(size);
    Ok(budget)
}

pub fn execution(milliseconds: Option<u64>) -> Result<Duration, &'static str> {
    let limit = match milliseconds {
        None => Duration::from_secs(2),
        Some(value @ 1..=60_000) => Duration::from_millis(value),
        Some(_) => return Err("timeout_ms must be between 1 and 60000"),
    };
    Ok(limit)
}

pub async fn render(
    Preview(limit): Preview,
    mut report: String,
    registry: Option<&jobs::Registry>,
) -> Result<String, command_output::Error> {
    let size = report.len();
    if size <= limit {
        return Ok(report);
    }
    let notice = match registry {
        Some(owner) => {
            let bytes = report.as_bytes();
            let path = jobs::retain_output(owner, bytes).await?;
            format!("\n[Truncated; read all {size} bytes at {path}]")
        }
        None => format!("\n[Truncated from {size} bytes; no session for retention]"),
    };
    let end = report.floor_char_boundary(limit - notice.len());
    report.truncate(end);
    report.push_str(&notice);
    Ok(report)
}
