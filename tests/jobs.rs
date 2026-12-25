use pank::{events, jobs};
use std::time::Duration;

#[tokio::test]
async fn batch_finishes_once_without_exposing_output() {
    let registry = jobs::Registry::default();
    let request = r#"{"action":"start_batch","commands":["printf private","exit 7"]}"#;
    let started = jobs::dispatch(&registry, None, "tool", request).await;
    assert_eq!(started.lines().count(), 2);
    let deadline = Duration::from_secs(60);
    let wait = jobs::next_notice(&registry);
    let notice = tokio::time::timeout(deadline, wait)
        .await
        .expect("batch completion")
        .text;
    assert!(notice.contains("Job 1 [exit status: 0]"));
    assert!(notice.contains("Job 2 [exit status: 7]"));
    assert!(!notice.contains("private"));
    let (sequence, report) = jobs::pending(&registry).await.expect("pending");
    assert_eq!(report, notice);
    jobs::acknowledge(&registry, sequence).await;
    assert!(jobs::pending(&registry).await.is_none());
    assert!(
        jobs::dispatch(&registry, None, "job", "1")
            .await
            .ends_with("private")
    );
}

#[tokio::test]
async fn live_completion_routing() {
    let registry = jobs::Registry::default();
    let path = std::env::temp_dir().join(format!("agent-{}.scm", std::process::id()));
    tokio::fs::write(
        &path,
        r#"
(define (job-command route args) (job-launch "[\"sleep 30\",\"sleep 30\"]" "custom"))
(define (job-feedback event) "started pair")"#,
    )
    .await
    .expect("launch policy");
    let file = Some(&*path);
    assert_eq!(
        jobs::dispatch(&registry, file, "tool", "{}").await,
        "started pair"
    );
    assert_eq!(jobs::running(&registry).await, 2);
    tokio::fs::write(&path,r#"
(define (job-complete id outcome group mode remaining state)
  (if (equal? remaining "1")
      "{\"state\":\"first\",\"ui\":\"only UI\"}"
      (string-append "{\"state\":\"\",\"model\":" (json-string (string-append state " " mode)) "}")))"#).await.expect("completion policy");
    jobs::shutdown(&registry).await.expect("shutdown");
    assert_eq!(jobs::running(&registry).await, 0);
    let deadline = Duration::from_secs(60);
    assert_eq!(
        tokio::time::timeout(deadline, jobs::next_notice(&registry))
            .await
            .expect("UI")
            .text,
        "only UI"
    );
    let (_, report) = jobs::pending(&registry).await.expect("model");
    assert_eq!(report, "first custom");
    tokio::fs::remove_file(path).await.expect("cleanup");
}

#[tokio::test]
async fn invalid_launch_is_not_executed() {
    let registry = jobs::Registry::default();
    for request in [
        r#"{"action":"start","command":"false","command":"true"}"#,
        r#"{"action":"start","command":"false","comm\u0061nd":"true"}"#,
        r#"{"action":"start","command":"true","extra":0}"#,
        r#"{"action":"start","command":"true","notify_on_exit":"false"}"#,
    ] {
        let result = jobs::dispatch(&registry, None, "tool", request).await;
        assert_eq!(result, "Invalid background arguments");
    }
    assert_eq!(
        jobs::dispatch(&registry, None, "jobs", "").await,
        "No background jobs."
    );
}

#[tokio::test]
async fn long_unicode_listing_keeps_every_job_id() {
    let registry = jobs::Registry::default();
    let command = format!(": # {}", "\u{1f980}".repeat(999));
    let request = serde_json::json!({"action":"start_batch","commands":vec![command; 6]});
    let raw = request.to_string();
    let deadline = Duration::from_secs(60);
    for _ in 0_usize..3 {
        let started = jobs::dispatch(&registry, None, "tool", &raw).await;
        assert_eq!(started.lines().count(), 6);
        let notice = jobs::next_notice(&registry);
        tokio::time::timeout(deadline, notice)
            .await
            .expect("batch completion");
    }
    let listing = jobs::dispatch(&registry, None, "jobs", "").await;
    assert!(listing.len() <= 0x1_0000);
    assert_eq!(listing.matches("\u{1f980}\u{2026} [truncated]").count(), 18);
    for id in 1_usize..=18 {
        assert!(listing.contains(&format!("Job {id} [")));
    }
}

#[tokio::test]
async fn bounded_output_and_explicit_stop() {
    let registry = jobs::Registry::default();
    let other = jobs::Registry::default();
    let command = r#"{"action":"start","command":"printf '%06000d' 1; printf 'tail'; exit 7"}"#;
    let started = jobs::dispatch(&registry, None, "tool", command).await;
    assert!(started.starts_with("Job 1 [running]"));
    let deadline = Duration::from_secs(60);
    let done = tokio::time::timeout(deadline, async {
        loop {
            let status = jobs::dispatch(&registry, None, "job", "1").await;
            if status.contains("exit status: 7") {
                break status;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("completion");
    assert!(done.ends_with("1tail"));
    assert_eq!(done.lines().last().expect("tail").len(), 4096);
    assert_eq!(
        jobs::dispatch(&other, None, "jobs", "").await,
        "No background jobs."
    );
    for _index in 0_u8..8 {
        let job = jobs::dispatch(
            &registry,
            None,
            "tool",
            r#"{"action":"start","command":"sleep 30"}"#,
        )
        .await;
        assert!(job.contains("[running]"));
    }
    assert_eq!(
        jobs::dispatch(&registry, None, "tool", command).await,
        "Eight jobs already running"
    );
    let stop = jobs::dispatch(&registry, None, "stop-job", "2").await;
    assert!(stop.starts_with("Job 2 [stopping]"));
    jobs::shutdown(&registry).await.expect("shutdown");
    assert_eq!(
        jobs::dispatch(&registry, None, "jobs", "")
            .await
            .matches("[stopped]")
            .count(),
        8
    );
}

#[tokio::test]
async fn process_keeps_worker_server_after_release() {
    let main = jobs::Registry::default();
    let emitter = events::Emitter::default();
    let rival = events::Emitter::default();
    let worker = jobs::worker(&main, "worker", emitter);
    let other = jobs::worker(&main, "other", rival);
    let command = r#"{"action":"start","command":"printf ready; sleep 60","timeout":0,"notify_on_exit":true}"#;
    let started = jobs::dispatch(&worker, None, "tool", command).await;
    assert!(started.starts_with("Job 1 [running]"));
    let denied = jobs::dispatch(&other, None, "stop-job", "1").await;
    assert!(denied.contains("No running job"));
    let before = jobs::snapshot(&main).await;
    assert_eq!(jobs::counts(&before), (0, 1));
    drop(before);
    jobs::release(&worker).await.expect("release");
    let after = jobs::snapshot(&main).await;
    assert_eq!(jobs::counts(&after), (1, 0));
    drop(after);
    assert_eq!(jobs::running(&main).await, 1);
    let deadline = Duration::from_secs(60);
    tokio::time::timeout(deadline, async {
        loop {
            let status = jobs::dispatch(&main, None, "job", "1").await;
            if status.ends_with("\nready") {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("server output");
    let stopped = jobs::dispatch(&main, None, "stop-job", "1").await;
    assert!(stopped.contains("Job 1 [stopping]"));
    jobs::shutdown(&main).await.expect("shutdown");
    assert!(jobs::pending(&main).await.is_none());
    assert!(jobs::pending(&worker).await.is_none());
    let notice = jobs::next_notice(&main);
    let timeout = Duration::from_millis(100);
    tokio::time::timeout(timeout, notice)
        .await
        .expect_err("private worker notice");
}

#[tokio::test]
async fn deferred_delivery_wakes_ui_and_preserves_model_notice() {
    let registry = jobs::Registry::default();
    jobs::set_delivery(&registry, jobs::DeliveryMode::Handoff).await;
    let command = r#"{"action":"start","command":"true","notify_on_exit":true}"#;
    let started = jobs::dispatch(&registry, None, "tool", command).await;
    assert!(started.starts_with("Job 1"));
    jobs::wait_for_delivery(&registry).await;
    assert!(jobs::pending(&registry).await.is_none());
    let mut notice = std::pin::pin!(jobs::next_notice(&registry));
    let short = Duration::from_millis(100);
    tokio::time::timeout(short, &mut notice)
        .await
        .expect_err("premature notice");
    jobs::set_delivery(&registry, jobs::DeliveryMode::Open).await;
    let (_, model) = jobs::pending(&registry).await.expect("model notice");
    let deadline = Duration::from_secs(60);
    let ui = tokio::time::timeout(deadline, notice)
        .await
        .expect("ui notice")
        .text;
    assert_eq!(model, ui);
}
