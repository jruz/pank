use crate::provider::Provider;
use std::{error, io, process, sync::atomic, time};
use steel::SteelErr;

static SEQUENCE: atomic::AtomicU64 = atomic::AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    Authentication,
    Configuration,
    Connection,
    Dns,
    Extension,
    Http,
    Internal,
    Protocol,
    Provider,
    Streaming,
    Timeout,
    Tls,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    Authenticate,
    Prepare,
    Response,
    Send,
    Stream,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Diagnosis {
    pub failure: Failure,
    pub stage: Stage,
    pub status: Option<u16>,
}

enum Outcome {
    Cancelled(Stage),
    Completed,
    Failed(Diagnosis),
}

pub struct Trace {
    outcome: Outcome,
    span: tracing::Span,
    started: time::Instant,
}

pub type Request = scopeguard::ScopeGuard<Trace, fn(Trace)>;

#[must_use]
pub const fn failure_name(failure: Failure) -> &'static str {
    match failure {
        Failure::Authentication => "authentication",
        Failure::Configuration => "configuration",
        Failure::Connection => "connection",
        Failure::Dns => "dns",
        Failure::Extension => "extension",
        Failure::Http => "http",
        Failure::Internal => "internal",
        Failure::Protocol => "protocol",
        Failure::Provider => "provider",
        Failure::Streaming => "streaming",
        Failure::Timeout => "timeout",
        Failure::Tls => "tls",
    }
}

#[must_use]
pub const fn stage_name(stage: Stage) -> &'static str {
    match stage {
        Stage::Authenticate => "authenticate",
        Stage::Prepare => "prepare",
        Stage::Response => "response",
        Stage::Send => "send",
        Stage::Stream => "stream",
    }
}

pub fn script(operation: &str, extension: Option<&str>, error: &SteelErr) {
    let name = error.kind().to_string();
    let kind = name.as_str();
    tracing::warn!(event = "script_failed", operation, extension, kind);
}

pub fn extension(extension: &str, operation: &str, failure: &str) {
    tracing::warn!(event = "extension_failed", extension, operation, failure);
}

pub fn handler(operation: &str, failure: &str) {
    tracing::warn!(event = "extension_failed", operation, failure);
}

fn cause<'chain>(
    parent: &'chain (dyn error::Error + 'static),
) -> Option<&'chain (dyn error::Error + 'static)> {
    let nested = parent
        .downcast_ref::<io::Error>()
        .and_then(io::Error::get_ref);
    match nested {
        Some(inner) => Some(inner),
        None => parent.source(),
    }
}

#[must_use]
pub fn network(error: &reqwest::Error) -> Failure {
    let first = error::Error::source(error);
    if error.is_timeout() {
        return Failure::Timeout;
    }
    if error.is_builder() {
        return Failure::Configuration;
    }
    if error.is_status() {
        return Failure::Http;
    }
    if error.is_dns() {
        return Failure::Dns;
    }
    if std::iter::successors(first, |parent| cause(*parent))
        .any(<dyn error::Error>::is::<rustls::Error>)
    {
        return Failure::Tls;
    }
    Failure::Connection
}

fn conclude(trace: Trace) {
    let Trace {
        outcome,
        span,
        started,
    } = trace;
    let elapsed_seconds = started.elapsed().as_secs_f64();
    span.in_scope(|| match outcome {
        Outcome::Cancelled(stage) => {
            let stage = stage_name(stage);
            tracing::info!(event = "request_cancelled", stage, elapsed_seconds);
        }
        Outcome::Completed => tracing::info!(event = "request_completed", elapsed_seconds),
        Outcome::Failed(diagnosis) => {
            let stage = stage_name(diagnosis.stage);
            let failure = failure_name(diagnosis.failure);
            let status = diagnosis.status;
            tracing::error!(
                event = "request_failed",
                stage,
                failure,
                status,
                elapsed_seconds
            );
        }
    });
}

#[must_use]
pub fn begin(operation: &'static str, provider: &Provider) -> Request {
    let number = SEQUENCE.fetch_add(1, atomic::Ordering::Relaxed);
    let request = format!("{:x}-{number}", process::id());
    let span = tracing::error_span!(
        "request",
        request = request.as_str(),
        operation,
        provider = provider.name.as_str(),
        model = provider.model.as_str(),
    );
    span.in_scope(|| tracing::info!(event = "request_started"));
    let trace = Trace {
        outcome: Outcome::Cancelled(Stage::Prepare),
        span,
        started: time::Instant::now(),
    };
    scopeguard::guard(trace, conclude)
}

#[must_use]
pub fn enter(request: &mut Request, stage: Stage) -> tracing::Span {
    request.outcome = Outcome::Cancelled(stage);
    request.span.clone()
}

pub fn fail(request: &mut Request, diagnosis: Diagnosis) {
    request.outcome = Outcome::Failed(diagnosis);
}

pub fn complete(mut request: Request) {
    request.outcome = Outcome::Completed;
}
