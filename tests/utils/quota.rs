use jiff::Timestamp;
use pank::{chat, context::Conversation, delay, edit, events, jobs, provider, steering};
use serde_json::json;
use std::time::Duration;
use tokio::{io::AsyncWriteExt as _, net, sync::mpsc, time};

async fn reject(mut socket: net::TcpStream) -> i64 {
    let reset = Timestamp::now().as_second() + 7;
    let body = json!({"error":{"type":"usage_limit_reached","resets_at":reset}});
    let response = format!(
        "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{body}"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("quota rejection");
    reset
}

async fn recover(
    server: &net::TcpListener,
    updates: &mut mpsc::Receiver<chat::Update>,
) -> Result<(), String> {
    let (socket, first, _) = super::capture(server).await;
    let input = first.get("input").expect("original prompt");
    let reset = reject(socket).await;
    let waiting = updates.recv().await.expect("quota pause");
    let chat::Update::Waiting(delay::Delay::Paused(pause)) = waiting else {
        return Err(format!("expected a quota pause, got {waiting:?}"));
    };
    assert!(pause.until.as_second() >= reset);
    let resumed = updates.recv().await.expect("automatic resume");
    assert_eq!(resumed, chat::Update::Resumed);
    assert!(Timestamp::now() >= pause.until);
    let (retry, second, _) = super::capture(server).await;
    assert_eq!(second.get("input"), Some(input));
    super::respond(retry, "recovered").await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn quota_reset_resumes_the_same_turn_once_without_input() {
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(binary);
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port();
    let local = Some(port);
    let client = reqwest::Client::new();
    let provider = provider::preset("codex/test:low").expect("provider");
    let registry = jobs::Registry::default();
    let turn = chat::Turn {
        agent: chat::Agent::Main(None),
        context: super::WINDOW,
        refresh_min_tokens: 50_000,
        handlers: None,
        origin: events::TurnOrigin::User,
        progress: None,
        registry: &registry,
        steering: steering::Steering::default(),
    };
    let policy = chat::Policy {
        response_timeout: None,
        resume: true,
        retries: 0,
        strategy: edit::Strategy::All,
    };
    let prompt = json!({"role":"user","content":"original"});
    let mut history = Conversation::default();
    let original = prompt.clone();
    history.history.push(original);
    let (sender, mut updates) = mpsc::channel(16);
    let run = chat::run_turn(
        &client,
        local,
        &provider,
        &mut history,
        &sender,
        turn,
        policy,
    );
    let deadline = Duration::from_secs(30);
    let pending = async { tokio::join!(run, recover(&server, &mut updates)) };
    let (result, recovery) = time::timeout(deadline, pending)
        .await
        .expect("quota recovery deadline");
    recovery.expect("automatic recovery");
    let reply = result.expect("resumed turn");
    assert_eq!(reply.text, "recovered");
    let answer = json!({"role":"assistant","content":"recovered"});
    assert_eq!(history.history, [prompt, answer]);
    drop(sender);
    while let Some(update) = updates.recv().await {
        assert!(!matches!(
            update,
            chat::Update::Waiting(_) | chat::Update::Resumed
        ));
    }
}
