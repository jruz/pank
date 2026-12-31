pub fn session<'request>(body: &'request serde_json::Value, call: &str) -> &'request str {
    let input = body
        .get("input")
        .and_then(serde_json::Value::as_array)
        .expect("input");
    let reply = input
        .iter()
        .rev()
        .find(|item| {
            item.get("call_id").and_then(serde_json::Value::as_str) == Some(call)
                && item.get("output").is_some()
        })
        .expect("spawn reply");
    let output = reply
        .get("output")
        .and_then(serde_json::Value::as_str)
        .expect("output");
    let (id, role) = output
        .strip_prefix("Subagent ")
        .expect("spawned subagent")
        .split_once(' ')
        .expect("session UUID and role");
    assert!(role.ends_with(") started.\nPank resumes you when the subagent finishes or fails. Continue other work or end your turn. Do not sleep or poll."), "{output}");
    let parts = id.split('-').map(str::len).collect::<Vec<_>>();
    assert_eq!(parts, [8, 4, 4, 4, 12]);
    assert!(
        id.bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
    );
    id
}
