use pank::jobs;
use std::time::Duration;

#[tokio::test]
async fn model_only_completion_wakes_worker_without_ui_notice() {
    let registry = jobs::Registry::default();
    let pid = std::process::id();
    let root = std::env::temp_dir().join(format!("pank-model-only-{pid}"));
    tokio::fs::create_dir(&root)
        .await
        .expect("fixture directory");
    let path = root.join("agent.scm");
    let policy = r#"
(define (job-command route args)
  (job-launch "[\"exec tail -f /dev/null\"]" args))
(define (job-requires-delivery mode) (if (equal? mode "silent") "true" "false"))
(define (job-feedback event) "started")
(define (job-complete id outcome group mode remaining state)
  (if (equal? mode "silent")
      "{\"state\":\"\",\"model\":\"worker report\"}"
      "{\"state\":\"\"}"))"#;
    tokio::fs::write(&path, policy).await.expect("policy");
    let policy_path = path.as_path();
    let file = Some(policy_path);
    let deadline = Duration::from_secs(60);
    let started = jobs::dispatch(&registry, file, "tool", "custom").await;
    assert_eq!(started, "started");
    let idle = jobs::wait_for_delivery(&registry);
    tokio::time::timeout(deadline, idle)
        .await
        .expect("custom job does not require delivery");
    assert_eq!(jobs::running(&registry).await, 1);
    let silent = jobs::dispatch(&registry, file, "tool", "silent").await;
    assert_eq!(silent, "started");
    let worker = async {
        tokio::select! {
            biased;
            notice = jobs::next_notice(&registry) => Some(notice.text),
            () = jobs::wait_for_delivery(&registry) => None,
        }
    };
    tokio::time::timeout(deadline, async {
        let waiting = tokio::select! {
            biased;
            () = jobs::wait_for_delivery(&registry) => false,
            () = std::future::ready(()) => true,
        };
        assert!(waiting, "silent job requires delivery");
        let (notice, shutdown) = tokio::join!(biased; worker, jobs::shutdown(&registry));
        assert_eq!(notice, None);
        shutdown.expect("job shutdown");
    })
    .await
    .expect("worker wakeup");
    tokio::fs::remove_dir_all(root).await.expect("cleanup");
    let (_, report) = jobs::pending(&registry).await.expect("model delivery");
    assert_eq!(report, "worker report");
}
