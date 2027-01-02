use tokio::{
    io::{self, AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _},
    net, process,
};

#[path = "utils/delegation.rs"]
mod delegation;

const BUILD: &str = "## Phase 1: Build\n\nKeep this original scope even if PLAN.md is renumbered. Do not select work by the old number.";

enum Scenario {
    Commentary,
    Invalid,
    Jobs,
    Limit,
    Partial,
    Policy,
    Preparation,
    Reply,
    Restart,
    SaveFailure,
    Shutdown,
    Silent,
    Steering,
    Streamed,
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

async fn respond(socket: net::TcpStream, output: serde_json::Value, text: &str) {
    respond_many(socket, &[output], text).await;
}

async fn respond_many(mut socket: net::TcpStream, output: &[serde_json::Value], text: &str) {
    let delta = serde_json::json!({"type":"response.output_text.delta","delta":text});
    let done = serde_json::json!({"type":"response.completed","response":{"output":output}});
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
    let args = serde_json::json!({"role":"builder","phase":1_u8});
    let call = serde_json::json!({"type":"function_call","name":"subagents_spawn","call_id":"a","arguments":args.to_string()});
    respond(socket, call, "").await;
}

async fn delegate(server: &net::TcpListener, expected: Option<&str>) {
    spawn_worker(server).await;
    let task = serde_json::json!([{"role":"user","content":BUILD}]);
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
    let id = delegation::session(&followup, "a");
    let expected = expected.replace("{session}", id);
    let notice = history.last().expect("notice");
    assert_eq!(
        notice.get("role").and_then(serde_json::Value::as_str),
        Some("developer")
    );
    assert_eq!(
        notice.get("content").and_then(serde_json::Value::as_str),
        Some(expected.as_str())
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
async fn gleam_can_suppress_worker_notices() {
    run(Scenario::Silent).await;
}

#[tokio::test]
async fn gleam_formats_typed_worker_settlement() {
    run(Scenario::Policy).await;
}

#[tokio::test]
async fn queued_steering_retries_failed_worker() {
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
async fn streamed_messages_keep_their_boundaries_without_completed_items() {
    run(Scenario::Streamed).await;
}

async fn streamed(server: &net::TcpListener) {
    let (mut socket, _) = capture(server).await;
    let response = concat!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"checking results\"}\n\n",
        "data: {\"type\":\"response.output_item.added\",\"item\":{\"type\":\"message\"}}\n\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"final \"}\n\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"answer\"}\n\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"output\":[]}}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("stream");
}

#[tokio::test]
async fn parent_can_retry_after_worker_save_failure() {
    run(Scenario::SaveFailure).await;
}

#[tokio::test]
async fn automatic_failure_rolls_back_before_headless_resume() {
    run(Scenario::Restart).await;
}

#[tokio::test]
async fn automatic_failure_retains_streamed_text_on_resume() {
    run(Scenario::Partial).await;
}

#[tokio::test]
async fn shutdown_preserves_queued_steering_on_resume() {
    run(Scenario::Shutdown).await;
}

async fn interrupt_notice(server: &net::TcpListener, scenario: &Scenario) {
    spawn_worker(server).await;
    let (parent, worker, _) = after_spawn(server).await;
    answer(parent, "waiting").await;
    answer(worker, "pending report").await;
    let (mut reply, body) = capture(server).await;
    assert!(last_input(&body).to_string().contains("pending report"));
    reply
        .write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        )
        .await
        .expect("headers");
    if matches!(scenario, Scenario::Partial) {
        reply
            .write_all(
                b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"partial answer\"}\n\n",
            )
            .await
            .expect("partial response");
    }
}

fn queued_message(label: &str) -> String {
    let content = "\u{754c}".repeat(12_000);
    format!("{label}{content}end-{label}")
}

async fn shutdown_with_steering(server: &net::TcpListener, root: &std::path::Path) {
    spawn_worker(server).await;
    let (initial, mut worker, _, spawned) = spawn_requests(server).await;
    let id = delegation::session(&spawned, "a");
    let custom=include_str!("../extensions/src/agent.gleam").replace("t.WorkerShutdown(id, messages, role) -> {",r#"t.WorkerShutdown(_, d.Arr([d.Str(text), ..]), _) -> case text { "a" <> _ -> d.Str("custom rejection: " <> text) _ -> d.Num(42) } t.WorkerShutdown(id, messages, role) -> {"#);
    let shutdown = root.join("agent.gleam");
    tokio::fs::write(shutdown, custom)
        .await
        .expect("shutdown policy");
    let first = queued_message("a");
    steer(initial, id, "first", &first).await;
    let (next, _) = capture(server).await;
    let second = queued_message("b");
    steer(next, id, "second", &second).await;
    let (mut parent, queued) = capture(server).await;
    assert!(
        last_input(&queued)
            .to_string()
            .contains(&format!("Message queued for subagent {id}."))
    );
    parent
        .write_all(b"HTTP/1.1 500 Failure\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await
        .expect("fail parent");
    assert_eq!(worker.read(&mut [0]).await.expect("worker shutdown"), 0);
}

async fn retry_notice(server: &net::TcpListener, scenario: &Scenario) {
    let (resumed, request) = capture(server).await;
    let input = request.get("input").expect("resumed input").to_string();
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
        assert_eq!(input.matches(": agent.gleam: worker-shutdown").count(), 1);
    } else {
        assert_eq!(input.matches("pending report").count(), 1);
        assert_eq!(input.matches("delegate").count(), 1, "{input}");
        assert!(!input.contains("function_call"), "{input}");
    }
    let partial = usize::from(matches!(scenario, Scenario::Partial));
    assert_eq!(input.matches("partial answer").count(), partial, "{input}");
    answer(resumed, "final answer").await;
}

fn messages(conclusion: &str) -> [serde_json::Value; 2] {
    let progress = serde_json::json!({"role":"assistant","content":"checking results"});
    let answer = serde_json::json!({"role":"assistant","content":[
        {"type":"output_text","text":"final "},
        {"type":"output_text","text":conclusion}
    ]});
    [progress, answer]
}

async fn commentary(server: &net::TcpListener, root: &std::path::Path) {
    spawn_worker(server).await;
    let (parent, worker, _, spawned) = spawn_requests(server).await;
    let id = delegation::session(&spawned, "a");
    answer(parent, "waiting").await;
    let args = serde_json::json!({"path":"config.gleam"});
    let tool = serde_json::json!({"type":"function_call","name":"read","call_id":"probe","arguments":args.to_string()});
    respond(worker, tool, "reading the file").await;
    let (reply, request) = capture(server).await;
    assert_eq!(
        last_input(&request).get("call_id"),
        Some(&serde_json::json!("probe"))
    );
    let report = messages("report");
    respond_many(reply, &report, "live draft").await;
    let (end, result) = capture(server).await;
    assert_eq!(
        last_input(&result)
            .get("content")
            .and_then(serde_json::Value::as_str),
        Some(format!("Subagent {id} (builder): final report\nReport unverifiable.").as_str())
    );
    let workers = root.join("subagents");
    let project = root.to_str().expect("project");
    let saved = pank::sessions::load(&workers, project, id)
        .await
        .expect("worker transcript");
    assert!(saved.history.ends_with(&report));
    let response = messages("answer");
    respond_many(end, &response, "parent draft").await;
}

#[tokio::test]
async fn settled_worker_can_stop_its_server_after_steering() {
    run(Scenario::Jobs).await;
}

async fn worker_job(socket: net::TcpStream, id: &str, action: serde_json::Value) {
    let call = serde_json::json!({"type":"function_call","name":format!("background_{id}"),"call_id":id,"arguments":action.to_string()});
    respond(socket, call, "").await;
}

async fn worker_server(server: &net::TcpListener) {
    spawn_worker(server).await;
    let (parent, worker, _) = after_spawn(server).await;
    let timeout: u64 = 0;
    let launch = serde_json::json!({"commands":[{"command":"sleep 60"}],"timeout":timeout});
    worker_job(worker, "start", launch).await;
    let (ready, body) = capture(server).await;
    assert!(
        last_input(&body)
            .to_string()
            .contains("Background job 1\\n\\n1. Started")
    );
    answer(parent, "waiting").await;
    answer(ready, "started").await;
    let (report, notice) = capture(server).await;
    let session = delegation::session(&notice, "a");
    steer(report, session, "resume", "stop server").await;
    let (waiting, resumed, _) = after_spawn(server).await;
    let id: u64 = 1;
    let stop = serde_json::json!({"id":id});
    worker_job(resumed, "stop", stop).await;
    let (done, result) = capture(server).await;
    assert!(
        last_input(&result)
            .to_string()
            .contains("Stopped background job 1")
    );
    answer(waiting, "waiting").await;
    answer(done, "stopped").await;
    let (end, _) = capture(server).await;
    answer(end, "final answer").await;
}

fn worker_directory(root: &std::path::Path) -> std::path::PathBuf {
    let base = root.join("subagents");
    let project = root.to_str().expect("project");
    pank::sessions::directory(&base, project)
}

async fn save_failure(server: &net::TcpListener, root: &std::path::Path) {
    spawn_worker(server).await;
    let (parent, worker, _, queued) = spawn_requests(server).await;
    let id = delegation::session(&queued, "a");
    let location = worker_directory(root);
    let directory = location.as_path();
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
    steer(report, id, "resume", "try again").await;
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
        Some(format!("Subagent {id} (builder): saved\nReport unverifiable.").as_str())
    );
    answer(end, "final answer").await;
}

async fn verify_assignment(server: &net::TcpListener, root: &std::path::Path) {
    spawn_worker(server).await;
    let (parent, queued) = capture(server).await;
    let id = delegation::session(&queued, "a");
    let path = worker_directory(root).join(format!("{id}.jsonl"));
    answer(parent, "waiting").await;
    let (socket, failure) = capture(server).await;
    let notice = last_input(&failure).to_string();
    assert!(
        notice.contains("failed:") && notice.contains("AGENTS.md"),
        "{notice}"
    );
    let data = tokio::fs::read_to_string(path)
        .await
        .expect("promised transcript");
    let saved = data
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).expect("entry"))
        .find(|entry| entry.get("type").and_then(serde_json::Value::as_str) == Some("message"))
        .expect("assignment");
    let assignment = serde_json::json!({"role":"user","content":BUILD});
    assert_eq!(saved.get("provider"), Some(&assignment));
    let agents = root.join("AGENTS.md");
    tokio::fs::write(agents, "Repaired worker instructions")
        .await
        .expect("repair");
    steer(socket, id, "b", "try again").await;
    let (waiting, worker, request) = after_spawn(server).await;
    assert!(request.to_string().contains("Repaired worker instructions"));
    let retry =
        serde_json::json!([{"role":"user","content":BUILD},{"role":"user","content":"try again"}]);
    assert_eq!(request.get("input"), Some(&retry));
    answer(waiting, "waiting").await;
    answer(worker, "prepared").await;
    let (end, result) = capture(server).await;
    assert!(
        last_input(&result)
            .to_string()
            .contains(&format!("Subagent {id} (builder): prepared"))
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

async fn steer(parent: net::TcpStream, id: &str, call_id: &str, message: &str) {
    let args = serde_json::json!({"id":id,"message":message});
    let call = serde_json::json!({"type":"function_call","name":"subagents_steer","call_id":call_id,"arguments":args.to_string()});
    respond(parent, call, "").await;
}

async fn steer_during_failure(server: &net::TcpListener) {
    spawn_worker(server).await;
    let (parent, mut worker, _, spawned) = spawn_requests(server).await;
    let id = delegation::session(&spawned, "a");
    steer(parent, id, "b", "try again").await;
    let (waiting, queued) = capture(server).await;
    assert!(
        last_input(&queued)
            .to_string()
            .contains(&format!("Message queued for subagent {id}."))
    );
    worker
        .write_all(b"HTTP/1.1 500 Failure\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await
        .expect("fail request");
    answer(waiting, "waiting").await;
    let (left, left_body) = capture(server).await;
    let (right, right_body) = capture(server).await;
    let ((retry, steered), (report, failed)) =
        if last_input(&left_body).get("role") == Some(&serde_json::json!("user")) {
            ((left, left_body), (right, right_body))
        } else {
            ((right, right_body), (left, left_body))
        };
    assert_eq!(
        last_input(&steered),
        &serde_json::json!({"role":"user","content":"try again"})
    );
    let notice = last_input(&failed);
    assert_eq!(
        notice.get("role").and_then(serde_json::Value::as_str),
        Some("developer")
    );
    let failure = notice.to_string();
    assert!(
        failure.contains("Worker execution failed") && failure.contains("500"),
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
        Some(format!("Subagent {id} (builder): recovered\nReport unverifiable.").as_str())
    );
    answer(end, "final answer").await;
}

#[tokio::test]
async fn dispatch_uses_the_advertised_gleam_limit() {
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
    let settings = directory.join("config.gleam");
    tokio::fs::write(
        settings,
        "import pank/config as c
pub fn settings() { c.Settings(..c.defaults(), request_retries: 0) }",
    )
    .await
    .expect("config");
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
    let deadline = std::time::Duration::from_secs(60);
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
        let unavailable = async {
            let (mut parent, _) = capture(&server).await;
            parent
                .write_all(
                    b"HTTP/1.1 500 Failure\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await
                .expect("provider failure");
        };
        let ((), combined) = tokio::join!(unavailable, command.output());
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
    let catalog = include_str!("../extensions/src/providers/codex/catalog.gleam")
        .replace("gpt-6.2-astra", "builder-model");
    let provider = root.join("providers/codex");
    tokio::fs::create_dir_all(&provider)
        .await
        .expect("provider");
    let models = provider.join("catalog.gleam");
    tokio::fs::write(models, catalog).await.expect("models");
    let config = r#"import pank/config as c
pub fn settings() {
  let builder = c.subagent("builder", "Build fixture", c.preset("codex/builder-model:medium"), ["read"])
  c.Settings(..c.defaults(), request_retries: 0, load_agents_md: c.NoAgentsMd, system_prompt: "Main fixture",
    subagents: [c.Subagent(..builder, load_agents_md: c.NoAgentsMd)])
}"#;
    let config = match scenario {
        Scenario::Jobs => config.replace("\"read\"", "\"background\", \"bash\""),
        Scenario::Limit => {
            let agent = root.join("agent.gleam");
            let override_source = include_str!("../extensions/src/agent.gleam")
                .replace("delegation(roles, 16_000)", "delegation(roles, 6)");
            tokio::fs::write(agent, override_source)
                .await
                .expect("limit override");
            config.to_owned()
        }
        Scenario::Invalid | Scenario::Policy | Scenario::Silent => {
            let policy = if matches!(scenario, Scenario::Invalid) {
                "d.Num(42)"
            } else if matches!(scenario, Scenario::Silent) {
                "d.Null"
            } else {
                r#"{let row=d.get(data,"settlement") d.Str(d.field(row,"role") <> " " <> d.field(row,"outcome") <> ": " <> d.field(data,"output"))}"#
            };
            let agent = root.join("agent.gleam");
            let code = include_str!("../extensions/src/agent.gleam").replace(
                "t.WorkerNotice(data) -> notice(data)",
                &format!("t.WorkerNotice(data) -> {policy}"),
            );
            tokio::fs::write(agent, code).await.expect("worker policy");
            config.to_owned()
        }
        Scenario::Preparation => config.replace(
            "..builder, load_agents_md: c.NoAgentsMd",
            r#"..builder, load_agents_md: c.AgentsMdFile("AGENTS.md")"#,
        ),
        Scenario::Restart
        | Scenario::Partial
        | Scenario::Shutdown
        | Scenario::Commentary
        | Scenario::Reply
        | Scenario::SaveFailure
        | Scenario::Steering
        | Scenario::Streamed => config.to_owned(),
    };
    let path = root.join("config.gleam");
    tokio::fs::write(path, config).await.expect("config");
}

async fn verify_interruption(root: &std::path::Path, port: &str, scenario: &Scenario) {
    let root = root.join("sessions");
    let project = format!("fixture-{port}");
    let mut history = pank::sessions::resume(&root, &project)
        .await
        .expect("resume");
    if matches!(scenario, Scenario::Partial) {
        assert_eq!(history.notice_starts, [4].into());
        assert_eq!(history.pending_notices.len(), 0);
        let partial = serde_json::json!({"role":"assistant","content":"partial answer"});
        assert_eq!(history.history.last(), Some(&partial));
    } else {
        assert!(history.notice_starts.is_empty());
        assert_eq!(history.pending_notices.len(), 1);
    }
    history.omitted.insert(1);
    pank::sessions::save(&root, &project, "123", &history)
        .await
        .expect("omit");
}

async fn run(scenario: Scenario) {
    let server = net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = server.local_addr().expect("address").port().to_string();
    let root = std::env::temp_dir().join(format!("pank-headless-{}-{port}", std::process::id()));
    configure(&root, &scenario).await;
    let plan = root.join("PLAN.md");
    tokio::fs::write(plan, "## Phase 1: Build")
        .await
        .expect("plan");
    let mut command = process::Command::new(env!("CARGO_BIN_EXE_pank"));
    command
        .kill_on_drop(true)
        .env("HOME", &root)
        .env_remove("PANK_EXTENSIONS_DIR")
        .env("PANK_CONFIG_DIR", &root)
        .current_dir(&root)
        .args(["--local-port", &port, "-p", "delegate", "--extensions-dir"])
        .arg(&root);
    let limit = std::time::Duration::from_secs(60);
    let result = tokio::time::timeout(limit, async {
        let process = command.output();
        let provider = async {
            let progress = "x".repeat(128);
            match scenario {
                Scenario::Shutdown => shutdown_with_steering(&server, &root).await,
                Scenario::Restart | Scenario::Partial => interrupt_notice(&server, &scenario).await,
                Scenario::Commentary => commentary(&server, &root).await,
                Scenario::SaveFailure => save_failure(&server, &root).await,
                Scenario::Jobs => worker_server(&server).await,
                Scenario::Limit => reject_oversized_message(&server).await,
                Scenario::Policy => {
                    let expected = format!("builder completed: {progress}worker report");
                    let notice: Option<&str> = Some(&expected);
                    delegate(&server, notice).await;
                }
                Scenario::Reply => {
                    let expected =
                        format!("Subagent {{session}} (builder): {progress}worker report\nReport unverifiable.");
                    let notice: Option<&str> = Some(&expected);
                    delegate(&server, notice).await;
                }
                Scenario::Invalid => {
                    delegate(&server, None).await;
                    let (socket, body) = capture(&server).await;
                    let input = body.get("input").expect("parent input").to_string();
                    assert_eq!(input.matches(": agent.gleam: worker-notice").count(), 1);
                    answer(socket, "final answer").await;
                }
                Scenario::Silent => delegate(&server, None).await,
                Scenario::Streamed => streamed(&server).await,
                Scenario::Steering => steer_during_failure(&server).await,
                Scenario::Preparation => verify_assignment(&server, &root).await,
            }
        };
        let ((), initial) = tokio::join!(provider, process);
        if matches!(scenario, Scenario::Commentary | Scenario::Streamed) {
            let sessions = root.join("sessions");
            let project = format!("fixture-{port}");
            let saved = pank::sessions::resume(&sessions, &project)
                .await
                .expect("parent transcript");
            let mut expected = messages("answer");
            if matches!(scenario, Scenario::Streamed) {
                expected[1] = serde_json::json!({"role":"assistant","content":"final answer"});
            }
            assert!(saved.history.ends_with(&expected));
        }
        if matches!(scenario, Scenario::Restart | Scenario::Partial | Scenario::Shutdown) {
            let failed = initial.expect("parent failed");
            assert!(!failed.status.success());
            if matches!(scenario, Scenario::Restart | Scenario::Partial) {
                verify_interruption(&root, &port, &scenario).await;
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
