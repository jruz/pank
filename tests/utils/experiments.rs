use super::{Fixture, call, capture, cli, fixture, reply, skill, success};
use serde_json::{Value, json};
use tokio::{fs, io::AsyncWriteExt as _, net};

const FIRST: &str = "3acb0b47-2834-4fdb-ae83-ddc16420f846";
const SECOND: &str = "ff0de082-8404-47b6-bf13-6955c7757e99";

async fn run(fixture: &Fixture, prompt: &str, flags: &[&str]) -> Value {
    let mut args = vec![
        "--json",
        "--print",
        prompt,
        "--session-dir",
        "runs",
        "--no-config",
        "--no-extensions",
        "--no-skills",
        "--skills",
        "guide",
        "--load-agents-md",
        "AGENTS.md",
    ];
    args.extend_from_slice(flags);
    let result = cli(fixture, &args).await;
    success(&result);
    serde_json::from_slice(&result.stdout).expect("report")
}

async fn respond(mut socket: net::TcpStream, output: &[Value], tokens: u32) {
    let event = json!({"type":"response.completed","response":{"output":output,"usage":{"input_tokens":tokens,"input_tokens_details":{"cached_tokens":3_u32},"output_tokens":7_u32}}});
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {event}\n\n"
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("response");
}

async fn serve(server: &net::TcpListener) {
    loop {
        let (socket, body) = capture(server).await;
        let input = body.get("input").expect("input").to_string();
        if input.contains("measure") && !input.contains("call_id") {
            assert!(input.contains("alpha") && !input.contains("beta"));
            let read = json!({"path":"guide/SKILL.md"});
            let code =
                json!({"paths":["guide/note.md","guide/missing"],"source":"return files[0]"});
            let missing = json!({"path":"guide/absent"});
            let calls = [
                call("read", "read", &read),
                call("codemode", "batch", &code),
                call("read", "missing", &missing),
            ];
            respond(socket, &calls, 23).await;
        } else {
            let answer = reply("done");
            respond(socket, &[answer], 11).await;
        }
    }
}

async fn verify_ephemeral(fixture: &Fixture) {
    let invalid = cli(fixture, &["--session-id", "../bad", "-p", "invalid"]).await;
    assert!(!invalid.status.success());
    let absent = cli(fixture, &["--resume", FIRST, "-p", "strict"]).await;
    assert!(!absent.status.success());
    let ephemeral = run(fixture, "private", &["--no-session", "--inject-skills"]).await;
    assert_eq!(ephemeral.get("session_path"), Some(&Value::Null));
    assert_eq!(ephemeral.get("injected_skills"), Some(&json!(["guide"])));
    assert_eq!(ephemeral.get("skill_reads"), Some(&json!([])));
    let root = fixture.root.join("runs");
    assert!(!fs::try_exists(&root).await.expect("ephemeral"));
}

async fn verify_empty_sessions(fixture: &Fixture) {
    let flags = ["--continue", "--effort", "high", "--fast"];
    let fresh = run(fixture, "fresh", &flags).await;
    assert_eq!(fresh.get("effort"), Some(&json!("high")));
    assert_eq!(fresh.get("fast"), Some(&json!(true)));
    let root = fixture.root.join("runs");
    let project = format!("fixture-{}", super::port(fixture));
    let empty = pank::context::Conversation::default();
    let id = "f41cae02-3401-4ad5-97bc-946e5af7a146";
    pank::sessions::save(&root, &project, id, &empty)
        .await
        .expect("empty session");
    let reopened = run(
        fixture,
        "reopened",
        &["--resume", id, "--effort", "high", "--fast"],
    )
    .await;
    assert_eq!(reopened.get("session_id"), Some(&json!(id)));
    assert_eq!(reopened.get("effort"), Some(&json!("high")));
    assert_eq!(reopened.get("fast"), Some(&json!(true)));
}

async fn verify_overrides(fixture: &Fixture) {
    let restored = run(fixture, "restore", &["--resume", SECOND, "--effort", "low"]).await;
    assert_eq!(restored.get("model"), Some(&json!("codex/gpt-6.1-sol")));
    assert_eq!(restored.get("effort"), Some(&json!("low")));
    assert_eq!(restored.get("fast"), Some(&json!(true)));
    let changed = run(
        fixture,
        "switch",
        &["--resume", SECOND, "--model", "codex/gpt-6.3-astra:medium"],
    )
    .await;
    assert_eq!(changed.get("model"), Some(&json!("codex/gpt-6.3-astra")));
    assert_eq!(changed.get("effort"), Some(&json!("medium")));
}

async fn verify(fixture: &Fixture) {
    verify_ephemeral(fixture).await;
    verify_empty_sessions(fixture).await;
    let root = fixture.root.join("runs");
    let first = ["--session-id", FIRST];
    let second = [
        "--session-id",
        SECOND,
        "--model",
        "codex/gpt-6.1-sol:high",
        "--fast",
    ];
    let (alpha, beta) = tokio::join!(run(fixture, "alpha", &first), run(fixture, "beta", &second));
    assert_eq!(alpha.get("session_id"), Some(&json!(FIRST)));
    assert_eq!(beta.get("session_id"), Some(&json!(SECOND)));
    assert_ne!(alpha.get("session_path"), beta.get("session_path"));
    assert_eq!(alpha.get("advertised_skills"), Some(&json!(["guide"])));
    assert_eq!(alpha.get("skill_reads"), Some(&json!([])));
    let path = alpha
        .get("session_path")
        .and_then(Value::as_str)
        .expect("path");
    let saved = fixture.root.join(path);
    assert!(saved.starts_with(&root) && fs::try_exists(saved).await.expect("saved"));
    let report = run(fixture, "measure", &first).await;
    assert_eq!(report.get("session_path"), alpha.get("session_path"));
    measurements(&report);
    let continued = run(fixture, "again", &["--resume", FIRST]).await;
    assert_eq!(continued.get("tool_calls"), Some(&json!([])));
    assert_eq!(continued.get("skill_reads"), Some(&json!([])));
    assert_eq!(continued.get("request_count"), Some(&json!(1_u32)));
    verify_overrides(fixture).await;
    let default = fixture.root.join("sessions");
    assert!(!fs::try_exists(default).await.expect("default directory"));
}

fn measurements(report: &Value) {
    assert!(report.get("prompt_hash").is_some_and(Value::is_string));
    assert_eq!(
        report
            .get("instruction_files")
            .and_then(Value::as_object)
            .expect("files")
            .len(),
        1
    );
    assert_eq!(report.get("text"), Some(&json!("done")));
    assert_eq!(report.get("input_tokens"), Some(&json!(11_u32)));
    assert_eq!(report.get("request_count"), Some(&json!(2_u32)));
    assert_eq!(
        report.get("totals"),
        Some(&json!({"input_tokens":34_u32,"cached_input_tokens":6_u32,"output_tokens":14_u32}))
    );
    assert_eq!(report.get("tool_failures"), Some(&json!(1_u32)));
    assert_eq!(
        report.pointer("/tool_calls/2/status"),
        Some(&json!("error"))
    );
    assert_eq!(
        report.pointer("/skill_reads/0/hash"),
        report.pointer("/skills/0/hash")
    );
    let references = report
        .pointer("/skills/0/references")
        .and_then(Value::as_object)
        .expect("references");
    assert_eq!(references.len(), 1);
    assert_eq!(
        report.pointer("/skill_reads/1/hash"),
        references.values().next()
    );
}

#[tokio::test]
async fn experiment_isolation_and_measurements() {
    let fixture = fixture("experiments", &[]).await;
    skill(&fixture.root, "guide", "guide", "Read [note](note.md)").await;
    let file = fixture.root.join("guide/note.md");
    fs::write(file, "fixture").await.expect("reference");
    let instructions = fixture.root.join("AGENTS.md");
    fs::write(instructions, "workspace")
        .await
        .expect("instructions");
    let deadline = std::time::Duration::from_secs(60);
    tokio::select! {
        () = serve(&fixture.server) => panic!("provider stopped"),
        result = tokio::time::timeout(deadline,verify(&fixture)) => result.expect("experiment"),
    }
    fs::remove_dir_all(fixture.root).await.expect("cleanup");
}
