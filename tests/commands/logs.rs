use crate::utils::binary::{run, stderr, stdout};

#[test]
fn shows_the_location_and_levels() {
    let output = run(&["logs"]);
    assert!(output.status.success());
    assert_eq!(stderr(&output), "");
    let text = stdout(&output);
    assert!(text.contains("logs/pank.jsonl"), "{text}");
    assert!(
        text.contains("--log-level off|error|warn|info|debug|trace"),
        "{text}"
    );
}
