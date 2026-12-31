use serde_json::{Map, Value};
use std::{
    fs, io,
    io::Write as _,
    os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _},
    path,
    sync::{OnceLock, atomic, mpsc},
    thread,
    time::Duration,
};
use tokio::sync::watch;
use tracing::{field, level_filters::LevelFilter, span};
use tracing_subscriber::{
    Layer,
    filter::Targets,
    fmt::{
        format::Writer,
        time::{FormatTime as _, SystemTime},
    },
    layer::{Context, SubscriberExt as _},
    registry::LookupSpan,
    util::{SubscriberInitExt as _, TryInitError},
};

pub const ARCHIVES: u8 = 3;
pub const FILE: &str = "pank.jsonl";
pub const FILE_LIMIT: u64 = 0x0010_0000;
const FIELDS: [&str; 21] = [
    "actual",
    "attempt",
    "delay_seconds",
    "elapsed_seconds",
    "event",
    "expected",
    "extension",
    "failure",
    "field",
    "hook",
    "kind",
    "limit",
    "model",
    "operation",
    "provider",
    "rejection",
    "request",
    "stage",
    "status",
    "turn_kind",
    "version",
];
const FLUSH_LIMIT: Duration = Duration::from_millis(500);
const QUEUE_LIMIT: usize = 1024;
const TEXT_LIMIT: usize = 128;
static FAILURES: OnceLock<watch::Receiver<Option<String>>> = OnceLock::new();

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Cannot locate logs: {0}")]
    Home(#[from] std::env::VarError),
    #[error("Cannot start logging: {0}")]
    Init(#[from] TryInitError),
    #[error("Logging already started")]
    Started,
    #[error("Some log entries were not saved")]
    Unsaved,
}

enum Message {
    Entry(String),
    Flush(mpsc::Sender<()>),
}

pub struct Logs {
    messages: mpsc::SyncSender<Message>,
}

struct Recorder {
    dropped: atomic::AtomicU64,
    messages: mpsc::SyncSender<Message>,
}

#[derive(Clone, Default)]
struct Fields(Map<String, Value>);

impl field::Visit for Fields {
    fn record_debug(&mut self, _field: &field::Field, _value: &dyn std::fmt::Debug) {}

    fn record_f64(&mut self, field: &field::Field, value: f64) {
        let number = value.into();
        keep(self, field, number);
    }

    fn record_str(&mut self, field: &field::Field, value: &str) {
        let text = value.chars().take(TEXT_LIMIT).collect::<String>();
        let entry = Value::String(text);
        keep(self, field, entry);
    }

    fn record_u64(&mut self, field: &field::Field, value: u64) {
        let number = value.into();
        keep(self, field, number);
    }
}

impl<S> Layer<S> for Recorder
where
    S: tracing::Subscriber + for<'lookup> LookupSpan<'lookup>,
{
    fn on_event(&self, event: &tracing::Event<'_>, ctx: Context<'_, S>) {
        let metadata = event.metadata();
        let mut fields = Fields::default();
        for span in ctx
            .event_scope(event)
            .into_iter()
            .flat_map(tracing_subscriber::registry::Scope::from_root)
        {
            if let Some(inherited) = span.extensions().get::<Fields>() {
                let parent = inherited.0.clone();
                fields.0.extend(parent);
            }
        }
        event.record(&mut fields);
        let origin = [
            ("timestamp", timestamp().into()),
            ("level", metadata.level().as_str().into()),
            ("target", metadata.target().into()),
            ("location", location(metadata).into()),
        ]
        .map(|(name, value)| (name.to_owned(), value));
        let mut entry = fields.0;
        entry.extend(origin);
        enqueue(self, entry);
    }

    fn on_new_span(&self, attrs: &span::Attributes<'_>, id: &span::Id, ctx: Context<'_, S>) {
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        if let Some(span) = ctx.span(id) {
            span.extensions_mut().insert(fields);
        }
    }
}

fn keep(fields: &mut Fields, field: &field::Field, value: Value) {
    let name = field.name();
    if FIELDS.contains(&name) {
        let key = name.to_owned();
        fields.0.insert(key, value);
    }
}

fn timestamp() -> String {
    let mut text = String::new();
    let mut writer = Writer::new(&mut text);
    match SystemTime.format_time(&mut writer) {
        Ok(()) => text,
        Err(error) => error.to_string(),
    }
}

fn location(metadata: &tracing::Metadata<'_>) -> Option<String> {
    let file = metadata.file()?;
    let line = metadata.line()?;
    Some(format!("{file}:{line}"))
}

fn enqueue(recorder: &Recorder, mut entry: Map<String, Value>) {
    let dropped = recorder.dropped.swap(0, atomic::Ordering::Relaxed);
    if dropped > 0 {
        let key = "dropped".to_owned();
        let count = dropped.into();
        entry.insert(key, count);
    }
    let record = Value::Object(entry);
    let line = format!("{record}\n");
    let message = Message::Entry(line);
    if let Err(_unsent) = recorder.messages.try_send(message) {
        recorder
            .dropped
            .fetch_add(dropped + 1, atomic::Ordering::Relaxed);
    }
}

fn prepare(directory: &path::Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    let permissions = fs::Permissions::from_mode(0o700);
    fs::set_permissions(directory, permissions)
}

fn open(file: &path::Path) -> io::Result<fs::File> {
    let output = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(file)?;
    let permissions = fs::Permissions::from_mode(0o600);
    output.set_permissions(permissions)?;
    Ok(output)
}

fn archive(directory: &path::Path, index: u8) -> path::PathBuf {
    let name = format!("{FILE}.{index}");
    directory.join(name)
}

fn rotate(directory: &path::Path) -> io::Result<()> {
    for index in (1..ARCHIVES).rev() {
        let current = archive(directory, index);
        if current.try_exists()? {
            let next = archive(directory, index + 1);
            fs::rename(current, next)?;
        }
    }
    let active = directory.join(FILE);
    let first = archive(directory, 1);
    fs::rename(active, first)
}

fn append(directory: &path::Path, line: &str) -> io::Result<()> {
    let lock = directory.join(".lock");
    let guard = open(&lock)?;
    guard.lock()?;
    let file = directory.join(FILE);
    let mut output = open(&file)?;
    let written = output.metadata()?.len();
    let length = line.len();
    let added = u64::try_from(length).map_err(io::Error::other)?;
    if written > 0 && written + added > FILE_LIMIT {
        rotate(directory)?;
        output = open(&file)?;
    }
    let bytes = line.as_bytes();
    output.write_all(bytes)
}

fn save(directory: &path::Path, line: &str, prepared: &mut bool) -> io::Result<()> {
    if !*prepared {
        prepare(directory)?;
        *prepared = true;
    }
    append(directory, line)
}

fn write(
    directory: &path::Path,
    messages: &mpsc::Receiver<Message>,
    failures: &watch::Sender<Option<String>>,
) {
    let mut prepared = false;
    for message in messages {
        match message {
            Message::Entry(line) => {
                if let Err(error) = save(directory, &line, &mut prepared) {
                    let reason = format!("{}: {error}", directory.display());
                    let failure = Some(reason);
                    failures.send_replace(failure);
                }
            }
            Message::Flush(flushed) => drop(flushed),
        }
    }
}

pub fn directory() -> Result<path::PathBuf, Error> {
    let root = crate::config::directory()?;
    let logs = root.join("logs");
    Ok(logs)
}

pub fn start(verbosity: LevelFilter) -> Result<Logs, Error> {
    let directory = directory()?;
    let (messages, received) = mpsc::sync_channel(QUEUE_LIMIT);
    let (failures, reports) = watch::channel(None);
    if let Err(_duplicate) = FAILURES.set(reports) {
        return Err(Error::Started);
    }
    thread::spawn(move || write(&directory, &received, &failures));
    let recorder = Recorder {
        dropped: atomic::AtomicU64::new(0),
        messages: messages.clone(),
    };
    let targets = Targets::new().with_target(env!("CARGO_PKG_NAME"), verbosity);
    let layer = recorder.with_filter(targets);
    tracing_subscriber::registry().with(layer).try_init()?;
    tracing::info!(event = "started", version = env!("CARGO_PKG_VERSION"));
    Ok(Logs { messages })
}

pub async fn failure() -> Option<String> {
    let mut reports = FAILURES.get()?.clone();
    match reports.wait_for(Option::is_some).await {
        Ok(reason) => reason.clone(),
        Err(error) => {
            tracing::debug!(%error);
            None
        }
    }
}

pub fn finish(logs: &Logs) -> Result<(), Error> {
    let (flushed, done) = mpsc::channel();
    let request = Message::Flush(flushed);
    if let Err(_unsent) = logs.messages.try_send(request) {
        return Err(Error::Unsaved);
    }
    if done.recv_timeout(FLUSH_LIMIT) == Err(mpsc::RecvTimeoutError::Timeout) {
        return Err(Error::Unsaved);
    }
    Ok(())
}
