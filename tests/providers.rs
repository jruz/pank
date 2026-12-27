use std::{path, process, time};
use tokio::{
    io::{self, AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _},
    net,
};

const ACME: &str = include_str!("fixtures/provider/acme.scm");
const DEEPSEEK_ANSWER: &str = include_str!("fixtures/deepseek/answer.json");
const CLAUDE: &str = "claude-agent/claude-opus-5-6:medium";
const STAND_IN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/claude");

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
    let endpoint = format!(
        "(register-provider \"deepseek\" (list (cons 'endpoint \"http://127.0.0.1:{port}/responses\")))"
    );
    let deepseek = providers.join("deepseek.scm");
    std::fs::write(deepseek, endpoint).expect("deepseek");
    let fixture = Fixture { home, port, server };
    select(&fixture, preset);
    fixture
}

fn select(fixture: &Fixture, preset: &str) {
    let config = format!("(define models '(\"{preset}\"))");
    let settings = fixture.home.join("config.scm");
    std::fs::write(settings, config).expect("config");
}

async fn claude(fixture: &Fixture, prompt: &str) -> process::Output {
    select(fixture, CLAUDE);
    let mut child = command(fixture, true);
    child
        .env("PATH", STAND_IN)
        .env("CLAUDE_FIXTURE", &fixture.home)
        .args(["--continue", "--print", prompt]);
    child.output().await.expect("process")
}

#[tokio::test]
async fn claude_tool_rounds_report_each_messages_usage_once() {
    let fixture = fixture(CLAUDE).await;
    let file = fixture.home.join("example.txt");
    std::fs::write(file, "fixture-stage").expect("tool input");
    let mut child = command(&fixture, true);
    let output = child
        .env("PATH", STAND_IN)
        .env("CLAUDE_FIXTURE", &fixture.home)
        .args([
            "--model",
            "claude-agent/claude-opus-5-6:high",
            "--json",
            "--print",
            "tools",
        ])
        .output()
        .await
        .expect("process");
    assert!(output.status.success(), "{:?}", output.stderr);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).expect("report");
    assert_eq!(report.get("request_count"), Some(&serde_json::json!(2_u32)));
    assert_eq!(
        report.get("totals"),
        Some(
            &serde_json::json!({"input_tokens":6200_u32,"cached_input_tokens":6000_u32,"output_tokens":10_u32})
        )
    );
    std::fs::remove_dir_all(fixture.home).expect("cleanup");
}

fn recorded(fixture: &Fixture, name: &str) -> String {
    let path = fixture.home.join(name);
    std::fs::read_to_string(path).expect("record")
}

fn command(fixture: &Fixture, local: bool) -> tokio::process::Command {
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_pank"));
    child
        .kill_on_drop(true)
        .current_dir(&fixture.home)
        .env("HOME", &fixture.home)
        .env("PANK_CONFIG_DIR", &fixture.home)
        .env("ACME_KEY", "dummy-key")
        .env("DEEPSEEK_API_KEY", "dummy-deepseek-key")
        .env_remove("PANK_EXTENSIONS_DIR")
        .env_remove("OPENAI_API_KEY");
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
    child.args(["-p", "probe"]);
    let limit = time::Duration::from_secs(60);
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
    let mut child = command(&fixture, local);
    child.args(["-p", "probe"]);
    let output = child.output().await.expect("process");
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
async fn deepseek_requests_carry_the_api_key() {
    let events: Vec<serde_json::Value> = serde_json::from_str(DEEPSEEK_ANSWER).expect("fixture");
    let (headers, _) = complete("deepseek/deepseek-v4-pro:max", false, &events).await;
    assert!(headers.starts_with("POST /responses HTTP/1.1"));
    assert!(headers.contains("authorization: Bearer dummy-deepseek-key"));
}

#[tokio::test]
async fn claude_sessions_continue_across_providers() {
    let fixture = fixture(CLAUDE).await;
    let first = claude(&fixture, "first prompt").await;
    assert_eq!(first.stdout, b"Reply 1\n", "{first:?}");

    select(&fixture, "codex/gpt-6.3-astra:medium");
    let mut codex = command(&fixture, true);
    codex.args(["--continue", "--print", "codex prompt"]);
    let events = answer();
    let ((_, body), switched) = tokio::join!(exchange(&fixture.server, &events), codex.output());
    assert_eq!(switched.expect("process").stdout, b"answer\n");
    assert_eq!(
        body.pointer("/input/1/content"),
        Some(&serde_json::json!("Reply 1"))
    );

    let last = claude(&fixture, "last prompt").await;
    assert_eq!(last.stdout, b"Reply 1\n", "{last:?}");
    let arguments = recorded(&fixture, "arguments");
    let resumed = arguments.lines().last().expect("arguments");
    assert!(resumed.ends_with("--resume stand-in --resume-session-at=reply-1"));
    let received = recorded(&fixture, "received");
    let prompt = received
        .lines()
        .rfind(|line| line.contains("last prompt"))
        .expect("prompt");
    assert!(prompt.contains("User: codex prompt\\n\\nAssistant: answer"));
    assert!(!prompt.contains("first prompt"));
    std::fs::remove_dir_all(&fixture.home).expect("cleanup");
}

#[tokio::test]
async fn claude_reports_a_missing_login_or_command() {
    let fixture = fixture(CLAUDE).await;
    let rejected = claude(&fixture, "signed-out").await;
    let errors = String::from_utf8(rejected.stderr).expect("utf8");
    assert!(errors.contains("Claude Code is signed out"), "{errors}");

    let mut child = command(&fixture, true);
    child.env("PATH", "/nonexistent").args(["-p", "probe"]);
    let missing = child.output().await.expect("process");
    let reason = String::from_utf8(missing.stderr).expect("utf8");
    assert!(reason.contains("Claude Code is not installed"), "{reason}");
    std::fs::remove_dir_all(&fixture.home).expect("cleanup");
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
