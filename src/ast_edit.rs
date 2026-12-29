use crate::{edit, identity};
use ast_grep_core::{AstGrep, Language as _, Pattern};
use ast_grep_language::SupportLang;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

const MAX_BYTES: usize = 1024 * 1024;
const MAX_REPORT: usize = 64 * 1024;
const LIFETIME: Duration = Duration::from_secs(300);

#[derive(Clone, Default)]
pub struct Previews(Arc<Mutex<VecDeque<Preview>>>);

struct Preview {
    count: usize,
    created: Instant,
    original: String,
    path: PathBuf,
    result: String,
    token: String,
}

#[derive(serde::Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Request {
    Apply {
        path: PathBuf,
        preview: String,
    },
    Preview {
        path: PathBuf,
        pattern: String,
        rewrite: String,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Edit(#[from] edit::Error),
    #[error("Unknown or expired preview; preview again")]
    Expired,
    #[error(transparent)]
    Identity(#[from] getrandom::Error),
    #[error("Invalid syntax in {0}")]
    Invalid(&'static str),
    #[error("Preview too large; narrow the pattern")]
    Large,
    #[error("No changes matched; revise the pattern or rewrite")]
    NoChange,
    #[error("Could not parse source: {0}")]
    Parse(String),
    #[error("Invalid ast-grep pattern: {0}")]
    Pattern(#[from] ast_grep_core::PatternError),
    #[error(transparent)]
    Task(#[from] tokio::task::JoinError),
    #[error("Unsupported language; use Rust, JavaScript, TypeScript, TSX or Python")]
    Unsupported,
    #[error(transparent)]
    Utf8(#[from] std::string::FromUtf8Error),
}

pub async fn execute(
    request: Request,
    canonical: PathBuf,
    previews: &Previews,
    limit: edit::BatchLimit,
) -> Result<edit::Applied, Error> {
    match request {
        Request::Preview {
            pattern, rewrite, ..
        } => {
            let (proposal, report) =
                tokio::task::spawn_blocking(move || preview(canonical, &pattern, &rewrite, limit))
                    .await??;
            let mut queue = previews.0.lock().await;
            queue.retain(|entry| entry.created.elapsed() < LIFETIME);
            if queue.len() >= 4 {
                queue.pop_front();
            }
            queue.push_back(proposal);
            drop(queue);
            Ok(report)
        }
        Request::Apply { preview, .. } => {
            let proposal = take(previews, &canonical, &preview).await?;
            let applied = tokio::task::spawn_blocking(move || apply(&proposal, limit)).await??;
            Ok(applied)
        }
    }
}

async fn take(previews: &Previews, path: &Path, token: &str) -> Result<Preview, Error> {
    let mut queue = previews.0.lock().await;
    let index = queue
        .iter()
        .position(|entry| entry.path == path && entry.token == token)
        .ok_or(Error::Expired)?;
    queue.remove(index).ok_or(Error::Expired)
}

fn apply(proposal: &Preview, limit: edit::BatchLimit) -> Result<edit::Applied, Error> {
    edit::validate_count(limit, proposal.count)?;
    if proposal.created.elapsed() >= LIFETIME {
        return Err(Error::Expired);
    }
    let path = &proposal.path;
    let (file, original) = edit::read_bounded(path, MAX_BYTES)?;
    if proposal.original != original {
        let changed = edit::Error::Changed.into();
        return Err(changed);
    }
    let applied = edit::publish(path, &file, &original, &proposal.result, proposal.count)?;
    Ok(applied)
}

fn preview(
    path: PathBuf,
    pattern: &str,
    rewrite: &str,
    limit: edit::BatchLimit,
) -> Result<(Preview, edit::Applied), Error> {
    let language = SupportLang::from_path(&path).ok_or(Error::Unsupported)?;
    if pattern.len() + rewrite.len() > MAX_REPORT {
        return Err(Error::Large);
    }
    let (_, original) = edit::read_bounded(&path, MAX_BYTES)?;
    let query = Pattern::try_new(pattern, language)?;
    if query.has_error() {
        let error = Error::Invalid("pattern");
        return Err(error);
    }
    let (result, matches) = transform(&original, language, query, rewrite, limit)?;
    let tree = AstGrep::try_new(&result, language).map_err(Error::Parse)?;
    if tree.root().get_inner_node().has_error() {
        let error = Error::Invalid("rewrite");
        return Err(error);
    }
    let token = identity::create()?;
    let summary = serde_json::json!({"matches":matches,"preview":token}).to_string();
    if summary.len() > MAX_REPORT {
        return Err(Error::Large);
    }
    let proposal = Preview {
        created: Instant::now(),
        token,
        path,
        original,
        result,
        count: matches.len(),
    };
    let report = edit::Applied {
        summary,
        lines: Vec::new(),
    };
    Ok((proposal, report))
}

fn transform(
    original: &str,
    language: SupportLang,
    query: Pattern,
    rewrite: &str,
    limit: edit::BatchLimit,
) -> Result<(String, Vec<serde_json::Value>), Error> {
    let tree = AstGrep::try_new(original, language).map_err(Error::Parse)?;
    let root = tree.root();
    if root.get_inner_node().has_error() {
        let error = Error::Invalid("source");
        return Err(error);
    }
    let mut result = String::new();
    let mut matches = Vec::new();
    let mut cursor = 0;
    let captures = rewrite.matches('$').count();
    let template_bytes = rewrite.len();
    let template_lines = rewrite.matches('\n').count();
    let mut remaining = MAX_REPORT;
    for node in root.find_all(query) {
        edit::validate_count(limit, matches.len() + 1)?;
        let range = node.range();
        let unchanged = original
            .get(cursor..range.start)
            .ok_or(edit::Error::Overlap)?;
        let bound = range.len().saturating_mul(captures + 1);
        if bound.saturating_add(template_bytes) > remaining {
            return Err(Error::Large);
        }
        let span = range.clone();
        let before = original.get(span).ok_or(edit::Error::Overlap)?;
        let newlines = before.matches('\n').count() * captures + template_lines;
        if newlines > 1024 {
            return Err(Error::Large);
        }
        let change = node.replace_by(rewrite);
        let replacement = String::from_utf8(change.inserted_text)?;
        let consumed = range.len() + replacement.len();
        remaining = remaining.checked_sub(consumed).ok_or(Error::Large)?;
        let line = node.start_pos().line() + 1;
        matches.push(serde_json::json!({"line":line,"before":before,"after":replacement}));
        result.push_str(unchanged);
        result.push_str(&replacement);
        cursor = range.end;
    }
    let tail = original.get(cursor..).ok_or(edit::Error::Overlap)?;
    result.push_str(tail);
    if result.len() > MAX_BYTES {
        return Err(Error::Large);
    }
    if original == result {
        return Err(Error::NoChange);
    }
    Ok((result, matches))
}
