use pank::{events, jobs};
use std::time::Duration;

async fn call(registry: &jobs::Registry, route: &str, args: serde_json::Value) -> String {
    let raw = args.to_string();
    jobs::dispatch(registry, None, route, &raw).await
}

async fn notice(registry: &jobs::Registry) -> String {
    let deadline = Duration::from_secs(30);
    let next = jobs::next_notice(registry);
    tokio::time::timeout(deadline, next)
        .await
        .expect("completion")
        .text
}

#[tokio::test]
async fn ordered_report_for_different_directories_and_failed_launch() {
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(binary);
    let registry = jobs::Registry::default();
    let request = serde_json::json!({"commands":[{"command":"sleep 0.3; pwd; exit 7","cwd":"/tmp"},{"command":"pwd","cwd":"/missing-directory"},{"command":"pwd","cwd":"/"}]});
    let started = call(&registry, "background_start", request).await;
    assert_eq!(started.matches("Background job 1").count(), 1, "{started}");
    assert!(
        started.contains("2. Launch failed \u{2014} pwd"),
        "{started}"
    );
    assert!(started.contains("3. Started \u{2014} pwd"));
    let report = notice(&registry).await;
    let first = report.find("1. Exited (7)").expect("first");
    let second = report
        .find("2. Launch failed \u{2014} pwd")
        .expect("second");
    let last = report.find("3. Exited (0)").expect("last");
    assert!(first < second && second < last);
    assert!(report.contains("\n/tmp\n"));
    assert!(report.ends_with("\n/\n"));
    let status = call(
        &registry,
        "background_status",
        serde_json::json!({"id":1_u64}),
    )
    .await;
    assert_eq!(status, report);
    let (sequence, pending) = jobs::pending(&registry).await.expect("model");
    assert_eq!(pending, report);
    jobs::acknowledge(&registry, sequence).await;
    assert!(jobs::pending(&registry).await.is_none());
}

#[tokio::test]
async fn invalid_launch_is_not_executed() {
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(binary);
    let registry = jobs::Registry::default();
    for request in [
        r#"{"commands":[],"commands":[]}"#,
        r#"{"commands":[],"extra":0}"#,
        r#"{"command":"false"}"#,
    ] {
        let result = jobs::dispatch(&registry, None, "background_start", request).await;
        assert_eq!(result, "Invalid background arguments");
    }
    for request in [
        r#"{"commands":[{"command":"true"},{"command":"false","command":"true"}]}"#,
        r#"{"commands":[{"command":"true","cwd":"/","c\u0077d":"/tmp"}],"timeout":1}"#,
        r#"{"commands":[{"command":"true","comm\u0061nd":"false"}]}"#,
    ] {
        let result = jobs::dispatch(&registry, None, "background_start", request).await;
        assert!(result.contains("duplicate field"), "{result}");
    }
    let listing = call(&registry, "background_list", serde_json::json!({})).await;
    assert_eq!(listing, "No active background jobs.");
    let history = call(
        &registry,
        "background_list",
        serde_json::json!({"include_completed":true}),
    )
    .await;
    assert_eq!(history, "No background jobs.");
}

#[tokio::test]
async fn bounded_output_and_deferred_delivery() {
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(binary);
    let registry = jobs::Registry::default();
    jobs::set_delivery(&registry, jobs::DeliveryMode::Handoff).await;
    let request =
        serde_json::json!({"commands":[{"command":"printf '%06000d' 1; printf tail; exit 7"}]});
    let started = call(&registry, "background_start", request).await;
    assert!(
        started.starts_with("Background job 1\n\n1. Started \u{2014} "),
        "{started}"
    );
    let status = loop {
        let output = call(
            &registry,
            "background_status",
            serde_json::json!({"id":1_u64}),
        )
        .await;
        if jobs::running(&registry).await == 0 && output.contains("Exited (7)") {
            break output;
        }
    };
    assert!(status.ends_with("1tail"));
    assert!(status.contains("job://1/1") && status.len() < 4096);
    assert!(!jobs::wake(&registry).await);
    assert!(jobs::pending(&registry).await.is_none());
    jobs::set_delivery(&registry, jobs::DeliveryMode::Open).await;
    assert!(jobs::wake(&registry).await);
    let report = notice(&registry).await;
    assert!(report.starts_with("Background job 1 finished\n\n1. Exited (7) ("));
    assert!(report.contains("job://1/1") && report.len() < 2048);
    assert!(report.ends_with("1tail"));
}

#[tokio::test]
async fn report_tails_count_characters_and_history_is_opt_in() {
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(binary);
    let registry = jobs::Registry::default();
    let letters = "\u{03bb}".repeat(1100);
    let command = format!("printf '{letters}'");
    let request = serde_json::json!({"commands":[{"command":command},{"command":"true"}]});
    let started = call(&registry, "background_start", request).await;
    assert_eq!(
        started,
        format!(
            "Background job 1\n\n1. Started \u{2014} {command}  [job://1/1]\n2. Started \u{2014} true  [job://1/2]\n\nYou will receive a message when all commands finish."
        )
    );
    let report = notice(&registry).await;
    let tail = report.lines().nth(3).expect("first command output");
    assert_eq!(tail, letters);
    let list = call(&registry, "background_list", serde_json::json!({})).await;
    assert_eq!(list, "No active background jobs.");
    let history = call(
        &registry,
        "background_list",
        serde_json::json!({"include_completed":true}),
    )
    .await;
    assert!(history.starts_with("Background job 1\n1. Exited (0) ("));
    assert_eq!(history.lines().count(), 3);
}

#[tokio::test]
async fn nine_commands_run_together_and_stop_silently() {
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(binary);
    let registry = jobs::Registry::default();
    let command = serde_json::json!({"command":"printf ready; sleep 60"});
    let request = serde_json::json!({"commands":vec![command;9]});
    let started = call(&registry, "background_start", request).await;
    assert!(started.contains("9. Started"), "{started}");
    let id = serde_json::json!({"id":1_u64});
    let deadline = Duration::from_secs(30);
    tokio::time::timeout(deadline, async {
        loop {
            let query = id.clone();
            let status = call(&registry, "background_status", query).await;
            if status.matches("\nready").count() == 9 {
                break;
            }
        }
    })
    .await
    .expect("concurrency");
    let target = id.clone();
    let stop = call(&registry, "background_stop", target).await;
    assert_eq!(stop, "Stopped background job 1");
    assert_eq!(jobs::running(&registry).await, 0);
    let stopped = call(&registry, "background_status", id).await;
    assert_eq!(stopped, "unknown background job: 1");
    let history = call(
        &registry,
        "background_list",
        serde_json::json!({"include_completed":true}),
    )
    .await;
    assert_eq!(history, "No background jobs.");
    assert!(!jobs::wake(&registry).await);
    assert!(jobs::pending(&registry).await.is_none());
    let short = Duration::from_millis(100);
    let next = jobs::next_notice(&registry);
    tokio::time::timeout(short, next)
        .await
        .expect_err("stopped job");
}

#[tokio::test]
async fn forgetting_a_completed_job_preserves_other_notices() {
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(binary);
    let registry = jobs::Registry::default();
    jobs::set_delivery(&registry, jobs::DeliveryMode::Handoff).await;
    let mut changes = jobs::subscribe(&registry);
    for _index in 0_u8..2 {
        let request = serde_json::json!({"commands":[{"command":"true"}]});
        let started = call(&registry, "background_start", request).await;
        assert!(started.contains("1. Started"));
    }
    let deadline = Duration::from_secs(30);
    tokio::time::timeout(deadline, async {
        while jobs::running(&registry).await > 0 {
            changes.changed().await.expect("completion");
        }
    })
    .await
    .expect("both reports prepared");
    let id = serde_json::json!({"id":1_u64});
    let emitter = events::Emitter::default();
    let other = jobs::worker(&registry, "other", emitter);
    assert_eq!(
        call(&other, "background_stop", id.clone()).await,
        "unknown background job: 1"
    );
    assert_eq!(
        call(&registry, "background_stop", id.clone()).await,
        "Stopped background job 1"
    );
    assert_eq!(
        call(&registry, "background_status", id).await,
        "unknown background job: 1"
    );
    jobs::set_delivery(&registry, jobs::DeliveryMode::Open).await;
    let (sequence, report) = jobs::pending(&registry).await.expect("remaining report");
    assert!(report.starts_with("Background job 2 finished"));
    assert!(!report.contains("Background job 1"));
    assert_eq!(notice(&registry).await, report);
    jobs::acknowledge(&registry, sequence).await;
    assert!(!jobs::wake(&registry).await);
    let short = Duration::from_millis(100);
    let next = jobs::next_notice(&registry);
    tokio::time::timeout(short, next)
        .await
        .expect_err("forgotten notice");
}

#[tokio::test]
async fn release_only_terminates_private_jobs() {
    let binary = std::path::Path::new(env!("CARGO_BIN_EXE_pank"));
    pank::runtime::initialize(binary);
    let main = jobs::Registry::default();
    let worker_events = events::Emitter::default();
    let worker = jobs::worker(&main, "worker", worker_events);
    let other_events = events::Emitter::default();
    let other = jobs::worker(&main, "other", other_events);
    let request = serde_json::json!({"commands":[{"command":"sleep 60"}],"timeout":0_u64});
    for owner in [&worker, &main, &other] {
        let command = request.clone();
        let started = call(owner, "background_start", command).await;
        assert!(started.contains("1. Started"));
    }
    for outsider in [&main, &other] {
        let id = serde_json::json!({"id":1_u64});
        let listing = call(outsider, "background_list", serde_json::json!({})).await;
        assert!(!listing.contains("Background job 1"));
        assert_eq!(
            call(outsider, "background_status", id.clone()).await,
            "unknown background job: 1"
        );
        assert_eq!(
            call(outsider, "background_stop", id).await,
            "unknown background job: 1"
        );
    }
    assert_eq!(jobs::running(&worker).await, 1);
    jobs::release(&worker).await.expect("release");
    assert_eq!(jobs::running(&worker).await, 0);
    assert_eq!(jobs::running_ids(&main).await, vec![2]);
    assert_eq!(jobs::running_ids(&other).await, vec![3]);
    assert!(jobs::pending(&worker).await.is_none());
    jobs::shutdown(&main).await.expect("main");
    jobs::release(&other).await.expect("other");
}
