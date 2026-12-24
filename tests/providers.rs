use std::{path, process, time};
use tokio::{
    io::{self, AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _},
    net,
};

const ACME: &str = r#"
(define (acme-body model effort instructions input tools cache)
  (string-append "{\"engine\":" model ",\"power\":" effort ",\"items\":" input "}"))
(define (acme-kind raw) (json-at raw "/kind"))
(define (acme-event kind) (if (equal? kind "piece") "text /value" "complete /value"))
(define (acme-complete payload)
  (string-append "{\"output\":[{\"role\":\"assistant\",\"content\":" payload "}],\"usage\":null}"))
(define (acme-item item) item)
(register-provider "acme"
  (list
    (cons 'label "Acme")
    (cons 'models '(("rocket" 100000 "low" "high")))
    (cons 'authentication '("bearer" "ACME_KEY"))
    (cons 'endpoint "http://127.0.0.1:PORT/launch?stream=1")
    (cons 'headers '(("X-Acme" "yes")))
    (cons 'session-headers '())
    (cons 'request-body acme-body)
    (cons 'event-kind acme-kind)
    (cons 'response-event acme-event)
    (cons 'normalize-complete acme-complete)
    (cons 'normalize-item acme-item)
    (cons 'quota-headers '())
    (cons 'quota-paths '())
    (cons 'status-endpoint #f)))
"#;

struct Fixture {
    home: path::PathBuf,
    port: u16,
    server: net::TcpListener,
}

async fn fixture(preset: &str) -> Fixture {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    let home = std::env::temp_dir().join(format!("pank-provider-{port}"));
    let providers = home.join("providers");
    std::fs::create_dir_all(&providers).expect("providers");
    let address = port.to_string();
    let definition = ACME.replace("PORT", &address);
    let provider = providers.join("acme.scm");
    std::fs::write(provider, definition).expect("provider");
    let config = format!("(define models '(\"{preset}\"))");
    let settings = home.join("config.scm");
    std::fs::write(settings, config).expect("config");
    Fixture { home, port, server }
}

fn command(fixture: &Fixture, local: bool) -> tokio::process::Command {
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_pank"));
    child
        .kill_on_drop(true)
        .current_dir(&fixture.home)
        .env("HOME", &fixture.home)
        .env("PANK_CONFIG_DIR", &fixture.home)
        .env("ACME_KEY", "dummy-key")
        .env_remove("PANK_EXTENSIONS_DIR")
        .env_remove("OPENAI_API_KEY")
        .args(["-p", "probe"]);
    if local {
        let port = fixture.port.to_string();
        child.args(["--local-port", &port]);
    }
    child
}

async fn exchange(
    server: &net::TcpListener,
    events: &[serde_json::Value],
) -> (String, serde_json::Value) {
    let (socket, _) = server.accept().await.expect("request");
    let mut reader = io::BufReader::new(socket);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert_ne!(reader.read_line(&mut headers).await.expect("headers"), 0);
    }
    let length = headers
        .lines()
        .find_map(|line| line.strip_prefix("content-length: "))
        .expect("length")
        .parse::<usize>()
        .expect("bytes");
    let mut data = vec![0; length];
    reader.read_exact(&mut data).await.expect("body");
    let frames = events
        .iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect::<Vec<_>>()
        .concat();
    let reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{frames}"
    );
    let bytes = reply.as_bytes();
    reader.into_inner().write_all(bytes).await.expect("reply");
    let body = serde_json::from_slice(&data).expect("json");
    (headers, body)
}

async fn complete(
    preset: &str,
    local: bool,
    events: &[serde_json::Value],
) -> (String, serde_json::Value) {
    let fixture = fixture(preset).await;
    let mut child = command(&fixture, local);
    let limit = time::Duration::from_secs(20);
    let run = async { tokio::join!(exchange(&fixture.server, events), child.output()) };
    let (request, result) = tokio::time::timeout(limit, run).await.expect("finished");
    std::fs::remove_dir_all(&fixture.home).expect("cleanup");
    let output = result.expect("process");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"answer\n");
    request
}

async fn rejected(preset: &str, local: bool) -> process::Output {
    let fixture = fixture(preset).await;
    let output = command(&fixture, local).output().await.expect("process");
    let window = time::Duration::from_millis(50);
    let incoming = fixture.server.accept();
    let contacted = tokio::time::timeout(window, incoming).await;
    assert!(contacted.is_err(), "{preset} sent a request");
    std::fs::remove_dir_all(&fixture.home).expect("cleanup");
    assert!(!output.status.success());
    output
}

fn answer() -> Vec<serde_json::Value> {
    vec![
        serde_json::json!({"type":"response.output_text.delta","delta":"answer"}),
        serde_json::json!({"type":"response.completed","response":{"output":[{"role":"assistant","content":"answer"}]}}),
    ]
}

#[tokio::test]
async fn codex_requests_identify_the_session() {
    let events = answer();
    let (headers, body) = complete("codex/gpt-6.3-astra:persistent", true, &events).await;
    assert!(headers.starts_with("POST /backend-api/codex/responses HTTP/1.1"));
    assert!(headers.contains("openai-beta: responses=experimental"));
    assert!(headers.contains("session-id: "));
    assert!(headers.contains("thread-id: "));
    assert!(!headers.contains("authorization: "));
    assert_eq!(
        body.pointer("/reasoning/effort"),
        Some(&serde_json::json!("persistent"))
    );
}

#[tokio::test]
async fn openai_requests_use_the_public_endpoint() {
    let events = answer();
    let (headers, body) = complete("openai/gpt-6.1-terra:none", true, &events).await;
    assert!(headers.starts_with("POST /v1/responses HTTP/1.1"));
    assert!(!headers.contains("openai-beta: "));
    assert!(!headers.contains("session-id: "));
    assert!(!headers.contains("authorization: "));
    assert_eq!(body.get("model"), Some(&serde_json::json!("gpt-6.1-terra")));
    assert_eq!(
        body.pointer("/reasoning/effort"),
        Some(&serde_json::json!("none"))
    );
}

#[tokio::test]
async fn custom_providers_define_their_own_protocol() {
    let events = [
        serde_json::json!({"kind":"piece","value":"answer"}),
        serde_json::json!({"kind":"end","value":"answer"}),
    ];
    let (headers, body) = complete("acme/rocket:high", false, &events).await;
    assert!(headers.starts_with("POST /launch?stream=1 HTTP/1.1"));
    assert!(headers.contains("authorization: Bearer dummy-key"));
    assert!(headers.contains("x-acme: yes"));
    let expected = serde_json::json!({
        "engine":"rocket",
        "power":"high",
        "items":[{"role":"user","content":"probe"}]
    });
    assert_eq!(body, expected);
}

#[tokio::test]
async fn invalid_presets_fail_before_a_request() {
    for (preset, reason) in [
        ("missing/rocket:low", "unknown provider missing"),
        ("acme/missing:low", "unknown model acme/missing"),
        ("openai/missing:low", "unknown model openai/missing"),
        (
            "acme/rocket:medium",
            "invalid reasoning effort medium for acme/rocket",
        ),
        (
            "codex/gpt-reserve:ultra",
            "invalid reasoning effort ultra for codex/gpt-reserve",
        ),
    ] {
        let output = rejected(preset, true).await;
        let errors = String::from_utf8(output.stderr).expect("utf8");
        assert!(errors.contains(reason), "{errors}");
    }
    let output = rejected("openai/gpt-6.1-sol:low", false).await;
    let errors = String::from_utf8(output.stderr).expect("utf8");
    assert!(errors.contains("Set OPENAI_API_KEY"), "{errors}");
}
