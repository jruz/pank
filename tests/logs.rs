use pank::{diagnostics, logs};
use std::{fs, os::unix::fs::PermissionsExt as _, path, process, time};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net,
};

const ACME: &str = include_str!("fixtures/provider/acme.gleam");
const LIMIT: time::Duration = time::Duration::from_secs(60);
const SENTINELS: [&str; 5] = [
    "sentinel-key",
    "sentinel-prompt",
    "sentinel-response",
    "sentinel-header",
    "sentinel-extension",
];

struct Fixture {
    home: path::PathBuf,
    local: Option<u16>,
    server: net::TcpListener,
}

async fn fixture(origin: &str) -> Fixture {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    let name = format!("pank-logs-{port}");
    let home = std::env::temp_dir().join(name);
    let providers = home.join("providers");
    fs::create_dir_all(&providers).expect("providers");
    let number = port.to_string();
    let address = origin.replace("PORT", &number);
    let local = (origin == "http://127.0.0.1:PORT").then_some(port);
    let definition = if local.is_some() {
        ACME.to_owned()
    } else {
        ACME.replace("https://fixture.invalid", &address)
    };
    let provider = providers.join("acme.gleam");
    fs::write(provider, definition).expect("provider");
    let settings = home.join("config.gleam");
    fs::write(
        settings,
        r#"import pank/config as c
pub fn settings() { c.Settings(..c.defaults(), models: [c.preset("acme/rocket:low")], request_retries: 0) }"#,
    )
    .expect("config");
    Fixture {
        home,
        local,
        server,
    }
}

fn command(fixture: &Fixture) -> tokio::process::Command {
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_pank"));
    if let Some(port) = fixture.local {
        let value = port.to_string();
        child.arg("--local-port").arg(value);
    }
    child
        .kill_on_drop(true)
        .current_dir(&fixture.home)
        .env("HOME", &fixture.home)
        .env("PANK_CONFIG_DIR", &fixture.home)
        .env("ACME_KEY", "sentinel-key")
        .env_remove("PANK_EXTENSIONS_DIR")
        .args(["-p", "sentinel-prompt"]);
    child
}

async fn reply(server: &net::TcpListener, response: &str) {
    let (mut socket, _) = server.accept().await.expect("request");
    let mut received = vec![0; 0x0001_0000];
    let count = socket.read(&mut received).await.expect("read");
    assert_ne!(count, 0);
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("reply");
}

async fn converse(fixture: &Fixture, response: &str) -> process::Output {
    let mut child = command(fixture);
    let run = async { tokio::join!(reply(&fixture.server, response), child.output()) };
    let ((), output) = tokio::time::timeout(LIMIT, run).await.expect("finished");
    output.expect("process")
}

async fn alone(fixture: &Fixture) -> process::Output {
    let mut child = command(fixture);
    let run = child.output();
    let result = tokio::time::timeout(LIMIT, run).await;
    result.expect("finished").expect("process")
}

fn recorded(fixture: &Fixture) -> Vec<serde_json::Value> {
    let file = fixture.home.join("logs").join(logs::FILE);
    let text = fs::read_to_string(file).expect("log");
    for sentinel in SENTINELS {
        assert!(!text.contains(sentinel), "{sentinel}: {text}");
    }
    text.lines()
        .map(|line| serde_json::from_str(line).expect("entry"))
        .collect()
}

fn entry<'entries>(
    entries: &'entries [serde_json::Value],
    event: &str,
) -> &'entries serde_json::Value {
    entries
        .iter()
        .find(|item| item.get("event").is_some_and(|name| name == event))
        .expect(event)
}

fn text<'entry>(entry: &'entry serde_json::Value, field: &str) -> &'entry str {
    entry
        .get(field)
        .and_then(serde_json::Value::as_str)
        .expect(field)
}

fn stream(events: &[serde_json::Value]) -> String {
    let frames = events
        .iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect::<Vec<_>>()
        .concat();
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nX-Trace: sentinel-header\r\nConnection: close\r\n\r\n{frames}"
    )
}

fn answer() -> String {
    stream(&[serde_json::json!({"kind":"end","value":"sentinel-response"})])
}

fn mode(path: &path::Path) -> u32 {
    let metadata = fs::metadata(path).expect("metadata");
    metadata.permissions().mode() & 0o777
}

fn clean(fixture: &Fixture) {
    fs::remove_dir_all(&fixture.home).expect("cleanup");
}

#[tokio::test]
async fn failed_requests_correlate_attempts_with_the_failure() {
    let fixture = fixture("http://127.0.0.1:PORT").await;
    let response = "HTTP/1.1 503 Service Unavailable\r\nX-Trace: sentinel-header\r\nContent-Length: 17\r\nConnection: close\r\n\r\nsentinel-response";
    let output = converse(&fixture, response).await;
    assert!(!output.status.success());
    let entries = recorded(&fixture);
    let attempt = entry(&entries, "attempt_answered");
    let failure = entry(&entries, "request_failed");
    assert_eq!(text(attempt, "request"), text(failure, "request"));
    assert_eq!(attempt.get("attempt"), Some(&serde_json::json!(1_u64)));
    assert_eq!(failure.get("status"), Some(&serde_json::json!(503_u64)));
    assert_eq!(text(failure, "failure"), "http");
    assert_eq!(text(failure, "stage"), "response");
    assert_eq!(text(failure, "provider"), "acme");
    assert!(
        failure
            .get("elapsed_seconds")
            .is_some_and(serde_json::Value::is_f64)
    );
    clean(&fixture);
}

#[tokio::test]
async fn completed_requests_exclude_the_conversation() {
    let fixture = fixture("http://127.0.0.1:PORT").await;
    let extension = r#"(on "message" (lambda (event) (error "sentinel-extension")))"#;
    let file = fixture.home.join("broken.scm");
    fs::write(file, extension).expect("extension");
    let response = answer();
    let mut child = command(&fixture);
    child.args(["--log-level", "trace"]);
    let run = async { tokio::join!(reply(&fixture.server, &response), child.output()) };
    let ((), output) = tokio::time::timeout(LIMIT, run).await.expect("finished");
    let output = output.expect("process");
    assert!(output.status.success(), "{output:?}");
    let entries = recorded(&fixture);
    entry(&entries, "request_completed");
    let failure = entry(&entries, "extension_failed");
    assert_eq!(text(failure, "extension"), "broken.scm");
    assert_eq!(text(failure, "operation"), "message");
    assert_eq!(text(failure, "failure"), "script failed");
    clean(&fixture);
}

#[tokio::test]
async fn network_failures_are_distinguished() {
    for (origin, expected) in [
        ("https://127.0.0.1:1", "connection"),
        ("https://pank.invalid", "dns"),
    ] {
        let fixture = fixture(origin).await;
        let output = alone(&fixture).await;
        assert!(!output.status.success());
        let entries = recorded(&fixture);
        for event in ["attempt_failed", "request_failed"] {
            let failure = entry(&entries, event);
            assert_eq!(text(failure, "failure"), expected);
            assert_eq!(text(failure, "stage"), "send");
        }
        clean(&fixture);
    }
}

#[tokio::test]
async fn tls_failures_are_distinguished() {
    let fixture = fixture("https://127.0.0.1:PORT").await;
    let output = converse(&fixture, "HTTP/1.1 400 Bad Request\r\n\r\n").await;
    assert!(!output.status.success());
    let entries = recorded(&fixture);
    let failure = entry(&entries, "request_failed");
    assert_eq!(text(failure, "failure"), "tls");
    clean(&fixture);
}

#[tokio::test]
async fn stream_failures_are_distinguished() {
    let partial = stream(&[serde_json::json!({"kind":"piece","value":"sentinel-response"})]);
    let rejected = stream(&[serde_json::json!({"kind":"fail","value":"sentinel-response"})]);
    let malformed = format!("{}data: sentinel-response\n\n", stream(&[]));
    for (response, expected) in [
        (partial, "streaming"),
        (rejected, "provider"),
        (malformed, "protocol"),
    ] {
        let fixture = fixture("http://127.0.0.1:PORT").await;
        let output = converse(&fixture, &response).await;
        assert!(!output.status.success(), "{expected}");
        let entries = recorded(&fixture);
        let failure = entry(&entries, "request_failed");
        assert_eq!(text(failure, "failure"), expected);
        assert_eq!(text(failure, "stage"), "stream");
        clean(&fixture);
    }
}

#[tokio::test]
async fn timeouts_are_distinguished() {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = server.local_addr().expect("address");
    let url = format!("http://{address}");
    let limit = time::Duration::from_millis(50);
    let request = reqwest::Client::new().get(url).timeout(limit);
    let error = request.send().await.expect_err("timeout");
    let failure = diagnostics::network(&error);
    assert_eq!(failure, diagnostics::Failure::Timeout);
}

#[tokio::test]
async fn rotation_bounds_private_files() {
    let fixture = fixture("http://127.0.0.1:PORT").await;
    let directory = fixture.home.join("logs");
    fs::create_dir_all(&directory).expect("logs");
    let open = fs::Permissions::from_mode(0o755);
    fs::set_permissions(&directory, open).expect("permissions");
    let size = usize::try_from(logs::FILE_LIMIT).expect("size");
    let active = directory.join(logs::FILE);
    let full = "x".repeat(size);
    fs::write(&active, full).expect("active");
    for index in 1..=logs::ARCHIVES {
        let name = format!("{}.{index}", logs::FILE);
        let archive = directory.join(name);
        let content = index.to_string();
        fs::write(archive, content).expect("archive");
    }
    let response = answer();
    let output = converse(&fixture, &response).await;
    assert!(output.status.success(), "{output:?}");
    recorded(&fixture);
    let mut names = fs::read_dir(&directory)
        .expect("logs")
        .map(|item| {
            item.expect("entry")
                .file_name()
                .into_string()
                .expect("name")
        })
        .collect::<Vec<_>>();
    names.sort();
    assert_eq!(
        names,
        [
            ".lock",
            "pank.jsonl",
            "pank.jsonl.1",
            "pank.jsonl.2",
            "pank.jsonl.3"
        ]
    );
    let last = directory.join("pank.jsonl.3");
    let oldest = fs::read_to_string(last).expect("oldest");
    assert_eq!(oldest, "2");
    assert_eq!(mode(&directory), 0o700);
    assert_eq!(mode(&active), 0o600);
    let first = directory.join("pank.jsonl.1");
    assert_eq!(mode(&first), 0o600);
    clean(&fixture);
}

#[tokio::test]
async fn unavailable_logs_are_reported_without_failing_the_turn() {
    let fixture = fixture("http://127.0.0.1:PORT").await;
    let obstacle = fixture.home.join("logs");
    fs::write(obstacle, "").expect("obstacle");
    let response = answer();
    let output = converse(&fixture, &response).await;
    assert!(output.status.success(), "{output:?}");
    let errors = String::from_utf8(output.stderr).expect("utf8");
    assert!(errors.contains("logs: "), "{errors}");
    clean(&fixture);
}

#[tokio::test]
async fn blocked_logs_do_not_delay_the_turn() {
    let fixture = fixture("http://127.0.0.1:PORT").await;
    let directory = fixture.home.join("logs");
    fs::create_dir_all(&directory).expect("logs");
    let guard = directory.join(".lock");
    let lock = fs::File::create(guard).expect("lock");
    lock.lock().expect("held");
    let response = answer();
    let output = converse(&fixture, &response).await;
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"sentinel-response\n");
    drop(lock);
    clean(&fixture);
}
