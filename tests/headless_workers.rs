use tokio::{
    io::{self, AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _},
    net, process,
};

enum Scenario {
    Commentary,
    ContextStop,
    Invalid,
    Limit,
    Policy,
    Preparation,
    Reply,
    Restart,
    SaveFailure,
    Shutdown,
    Silent,
    Steering,
}

async fn capture(server: &net::TcpListener) -> (net::TcpStream, serde_json::Value) {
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
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await.expect("body");
    let request = serde_json::from_slice(&body).expect("request JSON");
    (reader.into_inner(), request)
}

async fn respond(mut socket: net::TcpStream, output: serde_json::Value, text: &str) {
    let delta = serde_json::json!({"type":"response.output_text.delta","delta":text});
    let done = serde_json::json!({"type":"response.completed","response":{"output":[output]}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {delta}\n\ndata: {done}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("response");
}

async fn answer(socket: net::TcpStream, text: &str) {
    let message = serde_json::json!({"role":"assistant","content":text});
    respond(socket, message, text).await;
}

async fn spawn_worker(server: &net::TcpListener) {
    let (socket, request) = capture(server).await;
    assert!(
        request
            .get("tools")
            .expect("parent tools")
            .to_string()
            .contains("subagents")
    );
    let args = serde_json::json!({"action":"spawn","role":"builder","message":"inspect"});
    let call = serde_json::json!({"type":"function_call","name":"subagents","call_id":"a","arguments":args.to_string()});
    respond(socket, call, "").await;
}

async fn delegate(server: &net::TcpListener, expected: Option<&str>) {
    spawn_worker(server).await;
    let task = serde_json::json!([{"role":"user","content":"inspect"}]);
    let mut received_worker = false;
    let requests: usize = 2;
    for _ in 0..requests {
        let (connection, body) = capture(server).await;
        if body.get("input") == Some(&task) {
            assert!(!received_worker);
            received_worker = true;
            let tools = body.get("tools").expect("worker tools").to_string();
            assert!(!tools.contains("subagents"));
            let delta = "data: {\"type\":\"response.output_text.delta\",\"delta\":\"x\"}\n\n";
            let events = delta.repeat(128);
            let stream = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{events}data: {{\"type\":\"response.output_text.delta\",\"delta\":\"worker report\"}}\n\ndata: {{\"type\":\"response.completed\",\"response\":{{\"output\":[]}}}}\n\n"
            );
            let mut socket = connection;
            let bytes = stream.as_bytes();
            socket.write_all(bytes).await.expect("stream");
        } else {
            let input = body.get("input").expect("parent input").to_string();
            assert!(!input.contains("Tool failed:"), "{input}");
            let reply = if expected.is_some() {
                "waiting"
            } else {
                "final answer"
            };
            answer(connection, reply).await;
        }
    }
    assert!(received_worker);
    let Some(expected) = expected else { return };
    let (final_socket, followup) = capture(server).await;
    let history = followup
        .get("input")
        .and_then(serde_json::Value::as_array)
        .expect("history");
    let notice = history.last().expect("notice");
    assert_eq!(
        notice.get("role").and_then(serde_json::Value::as_str),
        Some("developer")
    );
    assert_eq!(
        notice.get("content").and_then(serde_json::Value::as_str),
        Some(expected)
    );
    answer(final_socket, "final answer").await;
}

#[tokio::test]
async fn headless_delivers_worker_notice_before_printing_final_answer() {
    run(Scenario::Reply).await;
}

#[tokio::test]
async fn invalid_worker_policy_reports_failure_to_the_parent() {
    run(Scenario::Invalid).await;
}

#[tokio::test]
async fn scheme_can_suppress_worker_notices() {
    run(Scenario::Silent).await;
}

#[tokio::test]
async fn scheme_formats_typed_worker_settlement() {
    run(Scenario::Policy).await;
}

#[tokio::test]
async fn queued_steering_preserves_failure_before_recovery() {
    run(Scenario::Steering).await;
}

#[tokio::test]
async fn instruction_failure_preserves_assignment() {
    run(Scenario::Preparation).await;
}

fn last_input(request: &serde_json::Value) -> &serde_json::Value {
    request
        .get("input")
        .and_then(serde_json::Value::as_array)
        .and_then(|items| items.last())
        .expect("last input")
}

#[tokio::test]
async fn only_the_final_worker_response_reaches_the_parent() {
    run(Scenario::Commentary).await;
}

#[tokio::test]
async fn parent_can_retry_after_worker_save_failure() {
    run(Scenario::SaveFailure).await;
}

#[tokio::test]
async fn context_stop_keeps_reply_and_rejects_late_steering() {
    run(Scenario::ContextStop).await;
}

#[tokio::test]
async fn automatic_failure_rolls_back_before_headless_resume() {
    run(Scenario::Restart).await;
}

#[tokio::test]
async fn shutdown_drains_worker_policies_before_headless_resume() {
    run(Scenario::Shutdown).await;
}

async fn context_stop(server: &net::TcpListener) {
    spawn_worker(server).await;
    let (parent, mut worker, _) = after_spawn(server).await;
    steer(parent, "late", "late instruction").await;
    let (waiting, queued) = capture(server).await;
    assert!(
        last_input(&queued)
            .to_string()
            .contains("Queued steering for 1")
    );
    answer(waiting, "waiting").await;
    worker.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":300000},\"output\":[{\"role\":\"assistant\",\"content\":\"finished work\"}]}}\n\n").await.expect("context stop");
    let (end, result) = capture(server).await;
    let notice = last_input(&result).to_string();
    assert!(
        notice.contains("context stop: finished work")
            && notice.contains("Rejected steering: late instruction"),
        "{notice}"
    );
    answer(end, "final answer").await;
}

async fn interrupt_notice(server: &net::TcpListener) {
    spawn_worker(server).await;
    let (parent, worker, _) = after_spawn(server).await;
    answer(parent, "waiting").await;
    answer(worker, "pending report").await;
    let (mut reply, body) = capture(server).await;
    assert!(last_input(&body).to_string().contains("pending report"));
    reply.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"discard partial\"}\n\n").await.expect("partial response");
}

fn queued_message(label: &str) -> String {
    let content = "\u{754c}".repeat(12_000);
    format!("{label}{content}end-{label}")
}

async fn shutdown_during_policy(server: &net::TcpListener, root: &std::path::Path) {
    spawn_worker(server).await;
    let (initial, worker, _) = after_spawn(server).await;
    let policy = root.join("agent.scm");
    let status = process::Command::new("mkfifo")
        .arg(&policy)
        .status()
        .await
        .expect("policy barrier");
    assert!(status.success());
    answer(worker, "pending report").await;
    let mut barrier = policy_barrier(&policy).await;
    tokio::fs::remove_file(policy)
        .await
        .expect("remove barrier");
    let custom = r#"(define (worker-shutdown id messages)
        (define text (json-text (json-at messages "/0")))
        (if (equal? (substring text 0 1) "a") (string-append "custom rejection: " text) 42))"#;
    let shutdown = root.join("agent.scm");
    tokio::fs::write(shutdown, custom)
        .await
        .expect("shutdown policy");
    let first = queued_message("a");
    steer(initial, "first", &first).await;
    let (next, _) = capture(server).await;
    let second = queued_message("b");
    steer(next, "second", &second).await;
    let (mut parent, queued) = capture(server).await;
    assert!(
        last_input(&queued)
            .to_string()
            .contains("Queued steering for 1")
    );
    parent
        .write_all(b"HTTP/1.1 500 Failure\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await
        .expect("fail parent");
    assert_eq!(parent.read(&mut [0]).await.expect("parent closed"), 0);
    let sessions = root.join("sessions/rust");
    let bundled = root.join(".config/pank/sessions/rust");
    while !sessions.exists() && !bundled.exists() {
        tokio::task::yield_now().await;
    }
    barrier
        .write_all(b"(define (worker-notice event) (json-text (json-at event \"/output\")))")
        .await
        .expect("release policy");
}

async fn retry_notice(server: &net::TcpListener, scenario: &Scenario) {
    let (resumed, request) = capture(server).await;
    let input = request.get("input").expect("resumed input").to_string();
    assert_eq!(input.matches("pending report").count(), 1, "{input}");
    if matches!(scenario, Scenario::Shutdown) {
        let first = queued_message("a");
        let second = queued_message("b");
        let notices = request
            .get("input")
            .and_then(serde_json::Value::as_array)
            .expect("messages")
            .iter()
            .filter_map(|item| item.get("content"))
            .map(serde_json::Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let expected = format!("custom rejection: {first}");
        assert!(notices.contains(&expected));
        assert_eq!(notices.matches(&first).count(), 1);
        assert_eq!(notices.matches(&second).count(), 1);
        assert_eq!(
            input
                .matches("Subagent 1: agent.scm: worker-shutdown")
                .count(),
            1
        );
    } else {
        assert_eq!(input.matches("delegate").count(), 1, "{input}");
        assert!(!input.contains("function_call"), "{input}");
    }
    assert!(!input.contains("discard partial"));
    answer(resumed, "final answer").await;
}

async fn commentary(server: &net::TcpListener) {
    spawn_worker(server).await;
    let (parent, worker, _) = after_spawn(server).await;
    answer(parent, "waiting").await;
    let args = serde_json::json!({"path":"config.scm"});
    let tool = serde_json::json!({"type":"function_call","name":"read","call_id":"probe","arguments":args.to_string()});
    respond(worker, tool, "reading the file").await;
    let (reply, request) = capture(server).await;
    assert_eq!(
        last_input(&request).get("call_id"),
        Some(&serde_json::json!("probe"))
    );
    let final_message = serde_json::json!({"role":"assistant","content":[{"type":"output_text","text":"final report"}]});
    respond(reply, final_message, "live draft").await;
    let (end, result) = capture(server).await;
    assert_eq!(
        last_input(&result)
            .get("content")
            .and_then(serde_json::Value::as_str),
        Some("Subagent 1 (builder): final report")
    );
    answer(end, "final answer").await;
}

async fn save_failure(server: &net::TcpListener, root: &std::path::Path) {
    spawn_worker(server).await;
    let (parent, worker, _, queued) = spawn_requests(server).await;
    let output = last_input(&queued)
        .get("output")
        .and_then(serde_json::Value::as_str)
        .expect("spawn reply");
    let path = output.strip_prefix("Queued 1: ").expect("transcript path");
    let directory = std::path::Path::new(path)
        .parent()
        .expect("worker directory");
    let saved = root.join("saved");
    tokio::fs::rename(directory, &saved)
        .await
        .expect("move worker history");
    tokio::fs::write(directory, "blocked")
        .await
        .expect("prevent saves");
    answer(parent, "waiting").await;
    answer(worker, "original reply").await;
    let (report, failure) = capture(server).await;
    let notice = last_input(&failure).to_string();
    assert!(
        notice.contains("Save failed:") && notice.contains("original reply"),
        "{notice}"
    );
    tokio::fs::remove_file(directory).await.expect("unblock");
    tokio::fs::rename(saved, directory).await.expect("restore");
    steer(report, "resume", "try again").await;
    let (waiting, retry, request) = after_spawn(server).await;
    assert!(
        request
            .get("input")
            .expect("history")
            .to_string()
            .contains("original reply")
    );
    answer(waiting, "waiting").await;
    answer(retry, "saved").await;
    let (end, result) = capture(server).await;
    assert_eq!(
        last_input(&result)
            .get("content")
            .and_then(serde_json::Value::as_str),
        Some("Subagent 1 (builder): saved")
    );
    answer(end, "final answer").await;
}

async fn verify_assignment(server: &net::TcpListener, root: &std::path::Path) {
    spawn_worker(server).await;
    let (parent, queued) = capture(server).await;
    let output = last_input(&queued)
        .get("output")
        .and_then(serde_json::Value::as_str)
        .expect("spawn output");
    let path = output.strip_prefix("Queued 1: ").expect("transcript path");
    answer(parent, "waiting").await;
    let (socket, failure) = capture(server).await;
    let notice = last_input(&failure).to_string();
    assert!(
        notice.contains("failed:") && notice.contains("AGENTS.md"),
        "{notice}"
    );
    let bytes = tokio::fs::read(path).await.expect("promised transcript");
    let saved: serde_json::Value = serde_json::from_slice(&bytes).expect("checkpoint");
    let assignment = serde_json::json!([{"role":"user","content":"inspect"}]);
    assert_eq!(saved.get("history"), Some(&assignment));
    let agents = root.join(".config/pank/AGENTS.md");
    tokio::fs::remove_dir(&agents)
        .await
        .expect("remove invalid instructions");
    tokio::fs::write(agents, "Repaired worker instructions")
        .await
        .expect("repair");
    steer(socket, "b", "try again").await;
    let (waiting, worker, request) = after_spawn(server).await;
    assert!(request.to_string().contains("Repaired worker instructions"));
    let retry = serde_json::json!([{"role":"user","content":"inspect"},{"role":"user","content":"try again"}]);
    assert_eq!(request.get("input"), Some(&retry));
    answer(waiting, "waiting").await;
    answer(worker, "prepared").await;
    let (end, result) = capture(server).await;
    assert!(
        last_input(&result)
            .to_string()
            .contains("Subagent 1 (builder): prepared")
    );
    answer(end, "final answer").await;
}

async fn after_spawn(
    server: &net::TcpListener,
) -> (net::TcpStream, net::TcpStream, serde_json::Value) {
    let (parent, worker, task, _) = spawn_requests(server).await;
    (parent, worker, task)
}

async fn spawn_requests(
    server: &net::TcpListener,
) -> (
    net::TcpStream,
    net::TcpStream,
    serde_json::Value,
    serde_json::Value,
) {
    let (first, request) = capture(server).await;
    let (second, other) = capture(server).await;
    if last_input(&request).get("output").is_some() {
        (first, second, other, request)
    } else {
        (second, first, request, other)
    }
}

async fn steer(parent: net::TcpStream, call_id: &str, message: &str) {
    let id: usize = 1;
    let args = serde_json::json!({"action":"steer","id":id,"message":message});
    let call = serde_json::json!({"type":"function_call","name":"subagents","call_id":call_id,"arguments":args.to_string()});
    respond(parent, call, "").await;
}

async fn policy_barrier(policy: &std::path::Path) -> net::unix::pipe::Sender {
    loop {
        let sender = net::unix::pipe::OpenOptions::new().open_sender(policy);
        if matches!(&sender, Err(error) if error.raw_os_error() == Some(nix::libc::ENXIO)) {
            tokio::task::yield_now().await;
            continue;
        }
        return sender.expect("open policy barrier");
    }
}

async fn steer_during_failure(server: &net::TcpListener, root: &std::path::Path) {
    spawn_worker(server).await;
    let (parent, mut worker, _) = after_spawn(server).await;
    steer(parent, "b", "try again").await;
    let (waiting, queued) = capture(server).await;
    assert!(
        last_input(&queued)
            .to_string()
            .contains("Queued steering for 1")
    );
    let policy = root.join("agent.scm");
    let status = process::Command::new("mkfifo")
        .arg(&policy)
        .status()
        .await
        .expect("policy barrier");
    assert!(status.success());
    worker
        .write_all(b"HTTP/1.1 500 Failure\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await
        .expect("fail request");
    let mut barrier = policy_barrier(&policy).await;
    tokio::fs::remove_file(policy)
        .await
        .expect("unlink policy barrier");
    steer(waiting, "c", "during settlement").await;
    let (next, second) = capture(server).await;
    assert!(
        last_input(&second)
            .to_string()
            .contains("Queued steering for 1")
    );
    independent_worker(server, next).await;
    let blocked = std::time::Duration::from_millis(250);
    assert!(
        tokio::time::timeout(blocked, server.accept())
            .await
            .is_err(),
        "request before notification policy completed"
    );
    let override_policy = r#"(define (worker-notice event)
        (string-append "barrier released: " (json-text (json-at event "/settlement/error"))))"#;
    let bytes = override_policy.as_bytes();
    barrier.write_all(bytes).await.expect("release policy");
    drop(barrier);
    verify_recovery(server).await;
}

async fn independent_worker(server: &net::TcpListener, next: net::TcpStream) {
    let args = serde_json::json!({"action":"spawn","role":"builder","message":"independent"});
    let call = serde_json::json!({"type":"function_call","name":"subagents","call_id":"d","arguments":args.to_string()});
    respond(next, call, "").await;
    let (parent, worker, _) = after_spawn(server).await;
    answer(parent, "waiting").await;
    answer(worker, "independent report").await;
    let (report, received) = capture(server).await;
    assert_eq!(
        last_input(&received)
            .get("content")
            .and_then(serde_json::Value::as_str),
        Some("Subagent 2 (builder): independent report")
    );
    let retry = serde_json::json!({"action":"steer","id":2_usize,"message":"continue"});
    let steer = serde_json::json!({"type":"function_call","name":"subagents","call_id":"e","arguments":retry.to_string()});
    respond(report, steer, "").await;
    let (waiting, resumed, request) = after_spawn(server).await;
    assert_eq!(
        last_input(&request)
            .get("content")
            .and_then(serde_json::Value::as_str),
        Some("continue")
    );
    answer(waiting, "waiting").await;
    answer(resumed, "second report").await;
    let (confirmation, body) = capture(server).await;
    assert_eq!(
        last_input(&body)
            .get("content")
            .and_then(serde_json::Value::as_str),
        Some("Subagent 2 (builder): second report")
    );
    answer(confirmation, "waiting").await;
}

async fn verify_recovery(server: &net::TcpListener) {
    let (left, left_body) = capture(server).await;
    let (right, right_body) = capture(server).await;
    let ((retry, steered), (report, failed)) =
        if last_input(&left_body).get("role") == Some(&serde_json::json!("user")) {
            ((left, left_body), (right, right_body))
        } else {
            ((right, right_body), (left, left_body))
        };
    let history = steered
        .get("input")
        .and_then(serde_json::Value::as_array)
        .expect("retry history");
    assert!(history.ends_with(&[
        serde_json::json!({"role":"user","content":"try again"}),
        serde_json::json!({"role":"user","content":"during settlement"}),
    ]));
    let notice = last_input(&failed);
    assert_eq!(
        notice.get("role").and_then(serde_json::Value::as_str),
        Some("developer")
    );
    let failure = notice.to_string();
    assert!(
        failure.contains("barrier released: Worker execution failed") && failure.contains("500"),
        "{failure}"
    );
    answer(report, "failure received").await;
    answer(retry, "recovered").await;
    let (end, result) = capture(server).await;
    assert_eq!(
        result
            .get("input")
            .expect("history")
            .to_string()
            .matches("Worker execution failed")
            .count(),
        1
    );
    assert_eq!(
        last_input(&result)
            .get("content")
            .and_then(serde_json::Value::as_str),
        Some("Subagent 1 (builder): recovered")
    );
    answer(end, "final answer").await;
}

#[tokio::test]
async fn dispatch_uses_the_advertised_scheme_limit() {
    run(Scenario::Limit).await;
}

async fn reject_oversized_message(server: &net::TcpListener) {
    spawn_worker(server).await;
    let (parent, request) = capture(server).await;
    assert_eq!(
        last_input(&request)
            .get("output")
            .and_then(serde_json::Value::as_str),
        Some("Tool failed: Expected a nonempty message up to 6 characters")
    );
    answer(parent, "final answer").await;
}

#[tokio::test]
async fn failed_headless_turn_saves_completed_tools_and_reports_save_errors() {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port().to_string();
    let root = std::env::temp_dir().join(format!("pank-failed-headless-{port}"));
    let directory = root.join(".config/pank");
    tokio::fs::create_dir_all(&directory).await.expect("home");
    let probe = root.join("probe");
    tokio::fs::write(probe, "retained output")
        .await
        .expect("probe");

    let mut command = process::Command::new(env!("CARGO_BIN_EXE_pank"));
    command
        .current_dir(&root)
        .kill_on_drop(true)
        .env("HOME", &root)
        .env_remove("PANK_CONFIG_DIR")
        .env_remove("PANK_EXTENSIONS_DIR")
        .args(["--local-port", &port, "-p", "read probe"]);
    let sessions = directory.join("sessions");
    let deadline = std::time::Duration::from_secs(20);
    tokio::time::timeout(deadline, async {
        let ((), failed) = tokio::join!(fail_after_tool(&server), command.output());
        let failed = failed.expect("headless");
        assert!(!failed.status.success());
        assert!(String::from_utf8_lossy(&failed.stderr).contains("500"));
        let project = format!("fixture-{port}");
        let saved = pank::sessions::resume(&sessions, &project)
            .await
            .expect("resume failed turn");
        let [user, call, result]: [_; 3] = saved.history.try_into().expect("complete round");
        assert_eq!(
            user,
            serde_json::json!({"role":"user","content":"read probe"})
        );
        assert_eq!(call.get("call_id"), result.get("call_id"));
        assert_eq!(
            result.get("output").and_then(serde_json::Value::as_str),
            Some("retained output")
        );
        let backup = root.join("previous");
        tokio::fs::rename(&sessions, backup)
            .await
            .expect("move sessions");
        tokio::fs::write(&sessions, "blocked")
            .await
            .expect("block persistence");
        let ((), combined) = tokio::join!(fail_after_tool(&server), command.output());
        let combined = combined.expect("failed persistence");
        assert!(!combined.status.success());
        let error = String::from_utf8_lossy(&combined.stderr);
        assert!(
            error.contains("500") && error.contains("saving the conversation also failed"),
            "{error}"
        );
    })
    .await
    .expect("headless failure scenario");
    tokio::fs::remove_dir_all(&root).await.expect("cleanup");
}

async fn fail_after_tool(server: &net::TcpListener) {
    let (parent, _) = capture(server).await;
    let args = serde_json::json!({"path":"probe"});
    let tool = serde_json::json!({"type":"function_call","name":"read","call_id":"check","arguments":args.to_string()});
    respond(parent, tool, "").await;
    let (mut next, request) = capture(server).await;
    assert_eq!(
        last_input(&request)
            .get("output")
            .and_then(serde_json::Value::as_str),
        Some("retained output")
    );
    next.write_all(b"HTTP/1.1 500 Failure\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await
        .expect("fail after tool");
}

async fn configure(root: &std::path::Path, scenario: &Scenario) {
    let share = root.join(".local/share");
    tokio::fs::create_dir_all(share).await.expect("directory");
    let config = r#"(define spinner #f) (define load-agents-md #f) (define system-prompt "Main fixture") (define subagents '(((name "builder") (load-agents-md #f) (model "codex/builder-model:medium") (system-prompt "Build fixture") (tools ("read")))))"#;
    let config = match scenario {
        Scenario::Limit => {
            let agent = root.join("agent.scm");
            tokio::fs::write(
                agent,
                "(define (delegation-schema roles) (delegation-schema-with-limit roles 6))",
            )
            .await
            .expect("limit override");
            config.to_owned()
        }
        Scenario::Invalid | Scenario::Policy | Scenario::Silent => {
            let policy = if matches!(scenario, Scenario::Invalid) {
                "(define (worker-notice event) 42)"
            } else if matches!(scenario, Scenario::Silent) {
                "(define (worker-notice event) #f)"
            } else {
                r#"(define (worker-notice event)
                    (string-append (json-text (json-at event "/settlement/role")) " "
                                   (json-text (json-at event "/settlement/outcome")) ": "
                                   (json-text (json-at event "/output"))))"#
            };
            let agent = root.join("agent.scm");
            tokio::fs::write(agent, policy)
                .await
                .expect("worker policy");
            config.to_owned()
        }
        Scenario::Preparation => {
            let invalid = root.join(".config/pank/AGENTS.md");
            tokio::fs::create_dir_all(invalid)
                .await
                .expect("invalid instruction file");
            config.replace("(load-agents-md #f)", "(load-agents-md #t)")
        }
        Scenario::ContextStop
        | Scenario::Restart
        | Scenario::Shutdown
        | Scenario::Commentary
        | Scenario::Reply
        | Scenario::SaveFailure
        | Scenario::Steering => config.to_owned(),
    };
    let path = root.join("config.scm");
    tokio::fs::write(path, config).await.expect("config");
}

async fn run(scenario: Scenario) {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port().to_string();
    let root = std::env::temp_dir().join(format!("pank-headless-{}-{port}", std::process::id()));
    configure(&root, &scenario).await;
    let mut command = process::Command::new(env!("CARGO_BIN_EXE_pank"));
    command
        .kill_on_drop(true)
        .env("HOME", &root)
        .env_remove("PANK_EXTENSIONS_DIR")
        .env("PANK_CONFIG_DIR", &root)
        .current_dir(&root)
        .args(["--local-port", &port, "-p", "delegate", "--extensions-dir"])
        .arg(&root);
    let limit = std::time::Duration::from_secs(20);
    let result = tokio::time::timeout(limit, async {
        let process = command.output();
        let provider = async {
            let progress = "x".repeat(128);
            match scenario {
                Scenario::Shutdown => shutdown_during_policy(&server, &root).await,
                Scenario::Restart => interrupt_notice(&server).await,
                Scenario::ContextStop => context_stop(&server).await,
                Scenario::Commentary => commentary(&server).await,
                Scenario::SaveFailure => save_failure(&server, &root).await,
                Scenario::Limit => reject_oversized_message(&server).await,
                Scenario::Policy => {
                    let expected = format!("builder completed: {progress}worker report");
                    let notice: Option<&str> = Some(&expected);
                    delegate(&server, notice).await;
                }
                Scenario::Reply => {
                    let expected = format!("Subagent 1 (builder): {progress}worker report");
                    let notice: Option<&str> = Some(&expected);
                    delegate(&server, notice).await;
                }
                Scenario::Invalid => {
                    delegate(&server, None).await;
                    let (socket, body) = capture(&server).await;
                    let input = body.get("input").expect("parent input").to_string();
                    assert_eq!(
                        input
                            .matches("Subagent 1: agent.scm: worker-notice")
                            .count(),
                        1
                    );
                    answer(socket, "final answer").await;
                }
                Scenario::Silent => delegate(&server, None).await,
                Scenario::Steering => steer_during_failure(&server, &root).await,
                Scenario::Preparation => verify_assignment(&server, &root).await,
            }
        };
        let ((), initial) = tokio::join!(provider, process);
        if matches!(scenario, Scenario::Restart | Scenario::Shutdown) {
            let failed = initial.expect("parent failed");
            assert!(!failed.status.success());
            if matches!(scenario, Scenario::Restart) {
                let root = root.join("sessions");
                let project = format!("fixture-{port}");
                let mut history = pank::sessions::resume(&root, &project)
                    .await
                    .expect("resume");
                assert!(history.notice_starts.is_empty());
                history.omitted.insert(1);
                pank::sessions::save(&root, &project, "123", &history)
                    .await
                    .expect("omit");
            }
            command.arg("--continue");
            tokio::join!(retry_notice(&server, &scenario), command.output())
        } else {
            ((), initial)
        }
    })
    .await;
    tokio::fs::remove_dir_all(&root).await.expect("cleanup");
    let ((), process) = result.expect("provider and process must finish before timeout");
    let output = process.expect("process");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"final answer\n");
}
