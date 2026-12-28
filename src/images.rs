use base64::{Engine as _, prelude::BASE64_STANDARD};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{self, Read as _, Seek as _},
    path::Path,
};

const LIMIT: usize = 4 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Image attachments exceed 4 MiB total (decoded)")]
    Attachments,
    #[error("Image requires valid base64 data")]
    Encoding(#[from] base64::DecodeError),
    #[error("Unsupported or invalid image; expected PNG or JPEG")]
    Format,
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("Preloaded images exceed 4 MiB total (raw)")]
    Preload,
    #[error("Image reads do not support text filters or paging")]
    Query,
    #[error("Image file exceeds 4 MiB")]
    Size,
}

pub enum Input {
    Image(Image),
    Text(String),
}

#[derive(Debug, Default)]
pub struct Report {
    pub bytes: usize,
    pub images: Vec<Image>,
    pub text: String,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Image {
    data: String,
    #[serde(rename = "type")]
    kind: &'static str,
    mime_type: &'static str,
    #[serde(skip)]
    raw_size: usize,
}

fn format(bytes: &[u8]) -> Result<&'static str, Error> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") && bytes.ends_with(b"IEND\xaeB`\x82") {
        return Ok("image/png");
    }
    if bytes.starts_with(b"\xff\xd8\xff") && bytes.ends_with(b"\xff\xd9") {
        return Ok("image/jpeg");
    }
    Err(Error::Format)
}

fn candidate(path: &Path, header: &[u8]) -> bool {
    let extension = path.extension().and_then(|value| value.to_str());
    let name = extension.map(str::to_ascii_lowercase);
    matches!(
        name.as_deref(),
        Some(
            "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "webp"
                | "bmp"
                | "tif"
                | "tiff"
                | "avif"
                | "heic"
                | "ico"
        )
    ) || header.starts_with(b"\x89PNG")
        || header.starts_with(b"\xff\xd8")
        || header.starts_with(b"GIF8")
        || (header.starts_with(b"RIFF") && header.get(8..12) == Some(b"WEBP"))
}

pub fn read(file: &mut File, path: &Path, filtered: bool) -> Result<Option<Image>, Error> {
    let mut header = [0; 12];
    let count = file.read(&mut header)?;
    file.rewind()?;
    let prefix = header.get(..count).ok_or(Error::Format)?;
    if !candidate(path, prefix) {
        return Ok(None);
    }
    if filtered {
        return Err(Error::Query);
    }
    let mut bytes = Vec::new();
    let maximum = u64::try_from(LIMIT + 1).map_err(io::Error::other)?;
    file.take(maximum).read_to_end(&mut bytes)?;
    let raw_size = bytes.len();
    if raw_size > LIMIT {
        return Err(Error::Size);
    }
    let mime_type = format(&bytes)?;
    let data = BASE64_STANDARD.encode(bytes);
    let image = Image {
        kind: "image",
        mime_type,
        data,
        raw_size,
    };
    let input = Some(image);
    Ok(input)
}

pub fn plain(text: String) -> Report {
    Report {
        text,
        ..Report::default()
    }
}

pub fn attach(report: &mut Report, mime: &str, data: String) -> Result<(), Error> {
    let remaining = LIMIT - report.bytes;
    if data.len() > remaining.div_ceil(3) * 4 {
        return Err(Error::Attachments);
    }
    let bytes = BASE64_STANDARD.decode(&data)?;
    let raw_size = bytes.len();
    if raw_size > remaining {
        return Err(Error::Attachments);
    }
    let mime_type = format(&bytes)?;
    if mime_type != mime {
        return Err(Error::Format);
    }
    report.bytes += raw_size;
    report.images.push(Image {
        kind: "image",
        mime_type,
        data,
        raw_size,
    });
    Ok(())
}

pub fn preload(image: &Image, total: usize) -> Result<usize, Error> {
    let size = total + image.raw_size;
    if size > LIMIT {
        return Err(Error::Preload);
    }
    Ok(size)
}

pub fn value(input: Input) -> Value {
    match input {
        Input::Text(text) => Value::String(text),
        Input::Image(image) => json!(image),
    }
}

pub fn display(input: Input) -> String {
    match input {
        Input::Text(text) => text,
        Input::Image(image) => summary(&image),
    }
}

pub fn summary(image: &Image) -> String {
    format!("[Image: {}]", image.mime_type)
}

pub fn details(text: &str, images: &[Image]) -> String {
    let summaries = images.iter().map(summary);
    let lines = std::iter::once(text)
        .filter(|line| !line.is_empty())
        .map(str::to_owned);
    lines.chain(summaries).collect::<Vec<_>>().join("\n")
}

pub fn text_size(item: &Value) -> usize {
    let encoded = item
        .get("output")
        .or_else(|| item.get("content"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|part| part.get("type").and_then(Value::as_str) == Some("image"))
        .filter_map(|part| part.get("data").and_then(Value::as_str))
        .map(str::len)
        .sum::<usize>();
    item.to_string().len().saturating_sub(encoded)
}

pub fn content(text: &str, images: &[Image]) -> Value {
    if images.is_empty() {
        return json!(text);
    }
    let mut parts = Vec::new();
    if !text.is_empty() {
        parts.push(json!({"type":"text", "text":text}));
    }
    let attachments = images.iter().map(|image| json!(image));
    parts.extend(attachments);
    Value::Array(parts)
}
