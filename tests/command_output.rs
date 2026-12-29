use pank::{events, jobs, tools};
use serde_json::json;
use tokio::time::{Duration, timeout};

async fn read(owner: &jobs::Registry, request: serde_json::Value) -> String {
    let raw = request.to_string();
    let registry = Some(owner);
    tools::read_observed(&raw, None, None, "", registry)
        .await
        .expect("read")
}

#[tokio::test]
async fn investigate() {
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(binary);
    let main = jobs::Registry::default();
    let events = events::Emitter::default();
    let worker = jobs::worker(&main, "test", events);
    let request=json!({"commands":[{"command":"echo one"},{"command":"echo before; echo 'assertion failed at sample.rs:42'; echo after; seq 25000; exit 1"}]}).to_string();
    let launch = jobs::dispatch(&worker, None, "background_start", &request).await;
    assert!(launch.contains("job://1/2"), "{launch}");
    let deadline = Duration::from_secs(8);
    let completion = jobs::next_notice(&worker);
    let report = timeout(deadline, completion)
        .await
        .expect("completion")
        .text;
    assert!(report.contains("sample.rs:42"), "{report}");
    let search = read(
        &worker,
        json!({"path":"job://1","pattern":"assertion","context":1_usize}),
    )
    .await;
    assert!(search.contains("job://1/2:2: assertion failed"), "{search}");
    assert!(search.contains("3: after"));
    let code=json!({"paths":[{"path":"job://1/2","start":2_usize,"end":2_usize},"Cargo.toml"],"source":"(define (run log source) (string-append log (substring source 0 9)))"}).to_string();
    let (progress, _steps) = tokio::sync::mpsc::unbounded_channel();
    let registry = Some(&worker);
    let combined = tools::code_observed(&code, &progress, None, None, "", registry)
        .await
        .expect("codemode");
    assert!(
        combined.contains("sample.rs:42") && combined.contains("[package]"),
        "{combined}"
    );
    let path = r#"{"path":"job://1"}"#;
    let reader = Some(&main);
    tools::read_observed(path, None, None, "", reader)
        .await
        .expect_err("another owner must not read the worker's output");
    let (text, success) = jobs::run(&main, None, r#"{"command":"echo own; seq 25000"}"#)
        .await
        .expect("shell");
    assert!(success && text.contains("job://2/1"), "{text}");
    jobs::release(&worker).await.expect("close");
    let closed = Some(&worker);
    tools::read_observed(path, None, None, "", closed)
        .await
        .expect_err("closed worker output must be unavailable");
    assert!(
        read(&main, json!({"path":"job://2","tail":1_usize}))
            .await
            .contains("25000")
    );
}

#[tokio::test]
async fn long_unicode_line_resumes_across_handoff() {
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(binary);
    let owner = jobs::Registry::default();
    let script = "printf 'before\\n'; printf '%016382d' 0; printf 'needle'; printf '\u{20ac}%.0s' {1..50000}; printf '\\nafter'";
    let args = json!({"command":script}).to_string();
    let (report, success) = jobs::run(&owner, None, &args).await.expect("shell");
    assert!(success, "{report}");
    let mut after = None::<String>;
    let mut result = String::new();
    for _ in 0..6_usize {
        let request =
            json!({"path":"job://1/1","pattern":"needle","context":1_usize,"after":after});
        let page = read(&owner, request).await;
        let (body, cursor) = page.rsplit_once("after: ").expect("cursor");
        for row in body.lines() {
            let (_, text) = row.split_once(": ").expect("numbered row");
            result.push_str(text);
        }
        if cursor == "3" {
            break;
        }
        assert!(cursor.starts_with("1+"), "{cursor}");
        assert_ne!(after.as_deref(), Some(cursor));
        jobs::set_delivery(&owner, jobs::DeliveryMode::Handoff).await;
        jobs::set_delivery(&owner, jobs::DeliveryMode::Open).await;
        let next = cursor.to_owned();
        after = Some(next);
    }
    let expected = format!(
        "before{}needle{}after",
        "0".repeat(16382),
        "\u{20ac}".repeat(50000)
    );
    assert_eq!(result.len(), expected.len());
    assert_eq!(result, expected);
}

#[tokio::test]
async fn report_preserves_diagnostics_among_passing_tests() {
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(binary);
    let owner = jobs::Registry::default();
    let script = "for i in {1..300}; do echo test case$i ... ok; done; printf 'thread panicked at src/lib.rs:42:7\\nassertion failed\\nerror TS2304\\nFAIL src/sample.test.ts:31\\n1) tests/home.spec.ts:7\\nfatal: rejected\\nerror: builder for fixture failed\\n'; seq 20000; exit 1";
    let args = json!({"command":script}).to_string();
    let (report, success) = jobs::run(&owner, None, &args).await.expect("shell");
    assert!(!success);
    let (_, summary) = report.split_once("[job://1/1]").expect("output link");
    assert!(!summary.contains("test case"));
    for diagnostic in [
        "300 passing tests",
        "src/lib.rs:42:7",
        "assertion failed",
        "error TS2304",
        "sample.test.ts:31",
        "home.spec.ts:7",
        "fatal: rejected",
        "builder for fixture",
    ] {
        assert!(summary.contains(diagnostic), "{summary}");
    }
}

#[tokio::test]
async fn wake_and_continue() {
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(binary);
    let owner = jobs::Registry::default();
    let request=json!({"commands":[{"command":"echo ready; sleep 1; echo ready; yes noisy | head -1000; printf last","ready":"ready","alert":"noisy"}]}).to_string();
    let launch = jobs::dispatch(&owner, None, "background_start", &request).await;
    assert!(launch.contains("job://"), "{launch}");
    let deadline = Duration::from_secs(5);
    let wake = jobs::wait_for_wake(&owner);
    timeout(deadline, wake).await.expect("wake");
    assert_eq!(jobs::running(&owner).await, 1);
    let first = read(&owner, json!({"path":"job://1"})).await;
    let (_, cursor) = first.split_once("after: ").expect("cursor");
    assert_eq!(cursor, "1");
    jobs::set_delivery(&owner, jobs::DeliveryMode::Handoff).await;
    jobs::set_delivery(&owner, jobs::DeliveryMode::Open).await;
    for expected in ["ready:", "alert:", "finished"] {
        let pending = jobs::next_notice(&owner);
        let notice = timeout(deadline, pending).await.expect("notice").text;
        assert!(notice.contains(expected), "{notice}");
    }
    let next = read(&owner, json!({"path":"job://1","after":cursor})).await;
    assert!(next.starts_with("job://1/1:2: ready"));
    assert!(next.contains("1003: last"));
}
