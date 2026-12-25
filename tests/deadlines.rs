use pank::{jobs, shell, tools};
use std::time::Duration;
use tokio::time;

#[tokio::test]
async fn shell_bounds_inherited_pipes_and_kills_the_group() {
    let marker = std::env::temp_dir().join(format!("pank-orphan-{}", std::process::id()));
    let command = format!("(sleep 3; touch '{}') & exit 0", marker.display());
    let timeout: u64 = 1;
    let arguments = serde_json::json!({"command":command,"timeout":timeout}).to_string();
    let shell = tools::execute("shell", &arguments);
    let limit = Duration::from_secs(60);
    let result = time::timeout(limit, shell).await.expect("deadline");
    assert!(matches!(
        result,
        Err(tools::Error::Shell(shell::Error::Timeout(1)))
    ));
    let grace = Duration::from_secs(3);
    time::sleep(grace).await;
    assert!(!marker.try_exists().expect("marker"));
}

#[tokio::test]
async fn configured_deadline_and_overrides() {
    let path = std::env::temp_dir().join(format!("pank-timeout-{}.scm", std::process::id()));
    tokio::fs::write(&path, r#"(define (command-timeout) "1")"#)
        .await
        .expect("policy");
    let policy = path.as_path();
    let file = Some(policy);
    let registry = jobs::Registry::default();
    for request in [
        r#"{"action":"start","command":"printf ready; sleep 30","timeout":0}"#,
        r#"{"action":"start_batch","commands":["sleep 30","true"]}"#,
        r#"{"action":"start","command":"sleep 30"}"#,
        r#"{"action":"start_batch","commands":["sleep 1.5","sleep 30"],"timeout":4}"#,
        r#"{"action":"start","command":"sleep 30","timeout":2,"notify_on_exit":true}"#,
    ] {
        let launched = jobs::dispatch(&registry, file, "tool", request).await;
        assert!(launched.contains("[running]"), "{launched}");
    }
    let check = async {
        let stalled = shell::text(file, r#"{"command":"sleep 30"}"#);
        let unlimited = shell::text(
            file,
            r#"{"command":"sleep 1.5; printf success","timeout":0}"#,
        );
        let (failure, success) = tokio::join!(stalled, unlimited);
        assert!(matches!(failure, Err(shell::Error::Timeout(1))));
        assert!(success.expect("unlimited").contains("success"));
        let notices: usize = 3;
        for _notice in 0..notices {
            jobs::next_notice(&registry).await;
        }
        let listing = jobs::dispatch(&registry, file, "jobs", "").await;
        for expected in [
            "Job 2 [Command timed out after 1s]",
            "Job 3 [exit status: 0]",
            "Job 4 [Command timed out after 1s]",
            "Job 5 [exit status: 0]",
            "Job 6 [Command timed out after 4s]",
            "Job 7 [Command timed out after 2s]",
        ] {
            assert!(listing.contains(expected), "{listing}");
        }
        let status = jobs::dispatch(&registry, file, "job", "1").await;
        assert!(status.contains("[running]") && status.ends_with("ready"));
        let stop = jobs::dispatch(&registry, file, "stop-job", "1").await;
        assert!(stop.contains("[stopping]"));
        jobs::shutdown(&registry).await.expect("stop");
        let final_status = jobs::dispatch(&registry, file, "job", "1").await;
        assert!(final_status.contains("[stopped]"));
    };
    let limit = Duration::from_secs(60);
    time::timeout(limit, check).await.expect("commands settled");
    tokio::fs::remove_file(path).await.expect("cleanup");
}
