use pank::jobs;
use std::time::Duration;

#[tokio::test]
async fn bounded_output_and_explicit_stop() {
    let registry = jobs::Registry::default();
    let other = jobs::Registry::default();
    let command = r#"{"action":"start","command":"printf '%06000d' 1; printf 'tail'; exit 7"}"#;
    let started = jobs::execute(&registry, command).await;
    assert!(started.starts_with("Job 1 [running]"));
    let deadline = Duration::from_secs(5);
    let done = tokio::time::timeout(deadline, async {
        loop {
            let status = jobs::status(&registry, 1).await;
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
    assert_eq!(jobs::list(&other).await, "No background jobs.");
    for _index in 0_u8..8 {
        let job = jobs::execute(&registry, r#"{"action":"start","command":"sleep 30"}"#).await;
        assert!(job.contains("[running]"));
    }
    assert_eq!(
        jobs::execute(&registry, command).await,
        "Eight jobs already running"
    );
    let stop = jobs::stop(&registry, 2).await;
    assert!(stop.starts_with("Job 2 [stopping]"));
    jobs::shutdown(&registry).await;
    assert_eq!(jobs::list(&registry).await.matches("[stopped]").count(), 8);
}
