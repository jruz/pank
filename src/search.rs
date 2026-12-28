use crate::lifecycle;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Find,
    Grep,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    path: Option<String>,
    pattern: String,
}

pub struct Command {
    flags: &'static [&'static str],
    path: String,
    pattern: String,
    program: &'static str,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Choose a directory inside the workspace")]
    Directory,
    #[error("{path}: search exited with status {code}: {output}")]
    Failed {
        code: i32,
        output: String,
        path: String,
    },
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("Search path is outside the workspace: {0}")]
    Outside(#[from] std::path::StripPrefixError),
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Event {
    Match {
        data: Hit,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Hit {
    line_number: usize,
    lines: Text,
    path: Text,
}

#[derive(Deserialize)]
struct Text {
    text: String,
}

#[must_use]
pub const fn name(kind: Kind) -> &'static str {
    match kind {
        Kind::Find => "find",
        Kind::Grep => "grep",
    }
}

async fn directory(base: Option<&Path>, path: Option<String>) -> Result<String, Error> {
    let Some(path) = path else {
        let current = String::from(".");
        return Ok(current);
    };
    let cwd = match base {
        Some(dir) => dir.to_owned(),
        None => std::env::current_dir()?,
    };
    let root = tokio::fs::canonicalize(cwd).await?;
    let candidate = root.join(&path);
    let target = tokio::fs::canonicalize(candidate).await?;
    if path.is_empty() || !tokio::fs::metadata(&target).await?.is_dir() {
        return Err(Error::Directory);
    }
    let relative = target.strip_prefix(root)?;
    let value = relative.to_str().ok_or(Error::Directory)?;
    Ok(format!("./{value}"))
}

pub async fn prepare(kind: Kind, checked: lifecycle::Checked<'_>) -> Result<Command, Error> {
    let arguments = lifecycle::arguments(&checked);
    let query: Query = serde_json::from_str(arguments)?;
    let cwd = lifecycle::directory(&checked);
    let path = directory(cwd, query.path).await?;
    let (program, flags): (_, &[_]) = match kind {
        Kind::Find => (
            "fd",
            &[
                "--type",
                "file",
                "--print0",
                "--show-errors",
                "--no-require-git",
                "--",
            ],
        ),
        Kind::Grep => ("rg", &["--no-config", "--json", "--no-require-git", "--"]),
    };
    let command = Command {
        program,
        flags,
        pattern: query.pattern,
        path,
    };
    Ok(command)
}

#[must_use]
pub fn process(command: &Command) -> tokio::process::Command {
    let mut child = tokio::process::Command::new(command.program);
    child
        .args(command.flags)
        .arg(&command.pattern)
        .arg(&command.path);
    child
}

fn quoted(value: &str) -> String {
    let escaped = value.replace('\'', "'\\''");
    format!("'{escaped}'")
}

#[must_use]
pub fn label(command: &Command) -> String {
    let flags = command.flags.join(" ");
    let pattern = quoted(&command.pattern);
    let path = quoted(&command.path);
    format!("{} {flags} {pattern} {path}", command.program)
}

fn matches(output: &str) -> Result<Vec<Value>, Error> {
    let mut rows = Vec::new();
    for line in output.lines() {
        if let Event::Match { data } = serde_json::from_str(line)? {
            let file = data.path.text.trim_start_matches("./");
            let text = data.lines.text.trim_end_matches(['\r', '\n']);
            rows.push(json!({"path": file, "line": data.line_number, "text": text}));
        }
    }
    Ok(rows)
}

pub fn result(
    kind: Kind,
    code: i32,
    output: &str,
    truncated: bool,
    path: &str,
) -> Result<Value, Error> {
    let (key, values) = match (kind, code) {
        (Kind::Find, 0_i32) => {
            let paths: Vec<_> = output
                .split_inclusive('\0')
                .filter_map(|record| record.strip_suffix('\0'))
                .map(|file| file.trim_start_matches("./"))
                .collect();
            ("paths", json!(paths))
        }
        (Kind::Grep, 0_i32 | 1_i32) => {
            let complete = output.rsplit_once('\n').map_or("", |(lines, _)| lines);
            let rows = matches(complete)?;
            ("matches", Value::Array(rows))
        }
        _ => {
            return Err(Error::Failed {
                path: path.to_owned(),
                code,
                output: output.to_owned(),
            });
        }
    };
    let report = json!({(key):values,"truncated":truncated,"full_output_path":path});
    Ok(report)
}
