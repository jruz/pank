use pank::config;
use std::os::unix::fs::MetadataExt as _;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _};

include!("../src/auth.rs");

fn token(expiry: u64, account: &str) -> String {
    let payload = serde_json::json!({
        "exp": expiry,
        "https://api.openai.com/auth": {"chatgpt_account_id": account}
    });
    let bytes = payload.to_string();
    let encoded = base64::prelude::BASE64_URL_SAFE_NO_PAD.encode(bytes);
    format!("header.{encoded}.dummy-signature")
}

async fn save_fixture(file: &path::Path, expiry: u64) -> serde_json::Value {
    let data = serde_json::json!({
        "access_token": token(expiry, "old-account"),
        "refresh_token": "dummy-refresh+&=",
        "id_token": "dummy-id",
        "custom": {"preserved": true}
    });
    let bytes = data.to_string();
    tokio::fs::write(file, bytes)
        .await
        .expect("dummy credentials");
    data
}

async fn capture_refresh(server: &tokio::net::TcpListener) -> tokio::net::TcpStream {
    let (socket, _) = server.accept().await.expect("loopback connection");
    let mut reader = tokio::io::BufReader::new(socket);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert_ne!(reader.read_line(&mut headers).await.expect("headers"), 0);
    }
    assert!(headers.starts_with("POST /oauth/token HTTP/1.1\r\n"));
    assert!(headers.contains("content-type: application/x-www-form-urlencoded"));
    assert!(!headers.contains("dummy-refresh"));
    let length = headers
        .lines()
        .find_map(|line| line.strip_prefix("content-length: "))
        .expect("content length")
        .parse::<usize>()
        .expect("length");
    let mut data = vec![0; length];
    reader.read_exact(&mut data).await.expect("form");
    assert_eq!(
        String::from_utf8(data).expect("utf8"),
        "grant_type=refresh_token&client_id=app_EMoamEEZ73f0CkXaXp7hrann&refresh_token=dummy-refresh%2B%26%3D"
    );
    reader.into_inner()
}

async fn respond_refresh(mut socket: tokio::net::TcpStream, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let bytes = response.as_bytes();
    socket.write_all(bytes).await.expect("reply");
}

async fn reply(server: &tokio::net::TcpListener, status: &str, body: &str) {
    let socket = capture_refresh(server).await;
    respond_refresh(socket, status, body).await;
}

async fn rotation(file: &path::Path, force: bool, expiry: u64, rotate: bool) {
    let original = save_fixture(file, expiry).await;
    let inode = tokio::fs::metadata(file).await.expect("old metadata").ino();
    let server = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback");
    let endpoint = format!(
        "http://{}/oauth/token",
        server.local_addr().expect("address")
    );
    let access = token(u64::MAX, "fresh-account");
    let fresh = if rotate {
        serde_json::json!({"access_token": access, "refresh_token": "rotated-dummy"})
    } else {
        serde_json::json!({"access_token": access})
    };
    let body = fresh.to_string();
    let policy = reqwest::redirect::Policy::none();
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(policy)
        .build()
        .expect("client");
    let ((), request) = tokio::join!(
        reply(&server, "200 OK", &body),
        authorize(&client, file, force, &endpoint)
    );
    let request = request.expect("refresh").build().expect("request");
    assert_eq!(
        request.url().as_str(),
        "https://chatgpt.com/backend-api/codex/responses"
    );
    assert_eq!(
        request
            .headers()
            .get("ChatGPT-Account-Id")
            .expect("account"),
        "fresh-account"
    );
    assert_eq!(
        request
            .headers()
            .get(reqwest::header::AUTHORIZATION)
            .expect("bearer"),
        &format!("Bearer {access}")
    );
    assert!(!format!("{request:?}").contains(&access));
    let saved_bytes = tokio::fs::read(file).await.expect("saved");
    let saved: serde_json::Value = serde_json::from_slice(&saved_bytes).expect("json");
    assert_eq!(saved.get("access_token"), fresh.get("access_token"));
    assert_eq!(saved.get("custom"), original.get("custom"));
    assert_eq!(saved.get("id_token"), original.get("id_token"));
    let expected_refresh = if rotate {
        "rotated-dummy"
    } else {
        "dummy-refresh+&="
    };
    assert_eq!(
        saved
            .get("refresh_token")
            .and_then(serde_json::Value::as_str),
        Some(expected_refresh)
    );
    let metadata = tokio::fs::metadata(file).await.expect("metadata");
    assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
    assert_ne!(metadata.ino(), inode);
}

async fn rejected_refresh(file: &path::Path, status: &str, body: &str) {
    save_fixture(file, 0).await;
    let before = tokio::fs::read(file).await.expect("before");
    let server = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback");
    let endpoint = format!(
        "http://{}/oauth/token",
        server.local_addr().expect("address")
    );
    let policy = reqwest::redirect::Policy::none();
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(policy)
        .build()
        .expect("client");
    let ((), result) = tokio::join!(
        reply(&server, status, body),
        authorize(&client, file, false, &endpoint)
    );
    let error = result.expect_err("reject invalid refresh");
    assert!(!format!("{error} {error:?}").contains("dummy-secret"));
    assert_eq!(tokio::fs::read(file).await.expect("unchanged"), before);
}

async fn fixture() {
    let file = config::credentials().expect("disposable HOME");
    let parent = file.parent().expect("directory");
    tokio::fs::create_dir_all(parent).await.expect("directory");
    save_fixture(&file, u64::MAX).await;
    let before = tokio::fs::read(&file).await.expect("before");
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    let request = codex(&client, false)
        .await
        .expect("unexpired credentials")
        .build()
        .expect("request");
    assert_eq!(
        request
            .headers()
            .get("ChatGPT-Account-Id")
            .expect("account"),
        "old-account"
    );
    assert_eq!(tokio::fs::read(&file).await.expect("unchanged"), before);
    rotation(&file, false, 0, true).await;
    let now = time::SystemTime::now()
        .duration_since(time::UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    rotation(&file, false, now + 30, false).await;
    rotation(&file, true, u64::MAX, true).await;
    cancelled_status_refresh(&file).await;
    rejected_refresh(&file, "401 Unauthorized", "dummy-secret").await;
    rejected_refresh(&file, "200 OK", r#"{"access_token":"dummy-secret"}"#).await;
    rejected_refresh(&file, "200 OK", r#""dummy-secret""#).await;
    let data = serde_json::json!({"access_token": token(u64::MAX, "bad\r\naccount"), "refresh_token": "dummy-secret"});
    let bytes = data.to_string();
    tokio::fs::write(&file, bytes)
        .await
        .expect("invalid account");
    codex(&client, false)
        .await
        .expect_err("invalid account header");
}

#[tokio::test]
async fn auth_refresh() {
    if std::env::var_os("PANK_AUTH_FIXTURE").is_some() {
        fixture().await;
        return;
    }
    let root = std::env::temp_dir().join(format!("pank-auth-test-{}", std::process::id()));
    tokio::fs::create_dir(&root).await.expect("isolated home");
    let binary = std::env::current_exe().expect("test executable");
    let status = tokio::process::Command::new(binary)
        .args(["--exact", "auth_refresh", "--nocapture"])
        .env("HOME", &root)
        .env_remove("PANK_CONFIG_DIR")
        .env("PANK_AUTH_FIXTURE", "1")
        .kill_on_drop(true)
        .status()
        .await
        .expect("fixture subprocess");
    tokio::fs::remove_dir_all(&root)
        .await
        .expect("remove dummy credentials");
    assert!(status.success());
}

async fn cancelled_status_refresh(file: &path::Path) {
    save_fixture(file, 0).await;
    let server = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback");
    let address = server.local_addr().expect("address");
    let endpoint = format!("http://{address}/oauth/token");
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    let status_client = client.clone();
    let status_file = file.to_path_buf();
    let url = endpoint.clone();
    let status =
        tokio::spawn(async move { authorize(&status_client, &status_file, false, &url).await });
    let server_connection = capture_refresh(&server).await;
    let (started, waiting) = tokio::sync::oneshot::channel();
    let model_client = client.clone();
    let model_file = file.to_path_buf();
    let model = tokio::spawn(async move {
        started.send(()).expect("model started");
        authorize(&model_client, &model_file, false, &endpoint).await
    });
    waiting.await.expect("concurrent model request");
    status.abort();
    let cancelled = status.await.expect_err("cancel status caller");
    assert!(cancelled.is_cancelled());
    let access = token(u64::MAX, "fresh-account");
    let fresh =
        serde_json::json!({"access_token":access,"refresh_token":"rotated-after-cancellation"});
    let body = fresh.to_string();
    respond_refresh(server_connection, "200 OK", &body).await;
    let deadline = time::Duration::from_secs(3);
    let request = tokio::time::timeout(deadline, model)
        .await
        .expect("model proceeds after refresh")
        .expect("model task")
        .expect("credentials")
        .build()
        .expect("model request");
    assert_eq!(
        request
            .headers()
            .get("ChatGPT-Account-Id")
            .expect("account"),
        "fresh-account"
    );
    let bytes = tokio::fs::read(file).await.expect("saved credentials");
    let saved: serde_json::Value = serde_json::from_slice(&bytes).expect("saved json");
    assert_eq!(saved.get("access_token"), fresh.get("access_token"));
    assert_eq!(saved.get("refresh_token"), fresh.get("refresh_token"));
    let window = time::Duration::from_millis(100);
    let incoming = server.accept();
    let additional = tokio::time::timeout(window, incoming).await;
    assert!(additional.is_err(), "one shared refresh");
    let directory = file.parent().expect("credential directory");
    let mut entries = tokio::fs::read_dir(directory)
        .await
        .expect("credential files");
    while let Some(entry) = entries.next_entry().await.expect("credential file") {
        let entry_path = entry.path();
        assert_ne!(
            entry_path.extension().and_then(std::ffi::OsStr::to_str),
            Some("tmp")
        );
    }
}
