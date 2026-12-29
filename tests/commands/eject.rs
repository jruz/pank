use std::path;
use tokio::{fs, process};

async fn eject(home: &path::Path, extension: &str) -> std::process::Output {
    process::Command::new(env!("CARGO_BIN_EXE_pank"))
        .env_remove("PANK_CONFIG_DIR")
        .env_remove("PANK_EXTENSIONS_DIR")
        .env("HOME", home)
        .args(["eject", extension])
        .output()
        .await
        .expect("eject")
}

#[tokio::test]
async fn copies_bundled_sources_without_overwriting_edits() {
    let home = std::env::temp_dir().join(format!("pank-eject-{}", std::process::id()));
    fs::create_dir(&home).await.expect("isolated home");
    let config = home.join(".config/pank");
    for name in [
        "input",
        "keybindings",
        "mouse",
        "instructions",
        "config",
        "models",
        "accounts",
        "agent",
        "tools",
        "statusline",
        "layout",
        "messages",
        "messenger",
        "woodpecker",
        "exa",
        "mcp",
        "activityline",
        "conversation",
    ] {
        let output = eject(&home, name).await;
        assert!(output.status.success(), "{output:?}");
        let (directory, file) = if matches!(name, "messenger" | "woodpecker" | "exa") {
            ("extensions/src", format!("listeners/{name}.gleam"))
        } else if matches!(
            name,
            "tools"
                | "agent"
                | "mcp"
                | "activityline"
                | "conversation"
                | "messages"
                | "statusline"
                | "input"
                | "keybindings"
                | "mouse"
                | "layout"
                | "config"
                | "models"
                | "accounts"
        ) {
            ("extensions/src", format!("{name}.gleam"))
        } else {
            ("extensions", format!("{name}.scm"))
        };
        let source = path::Path::new(directory).join(&file);
        let copy = config.join(&file);
        assert_eq!(
            fs::read(source).await.expect("bundled"),
            fs::read(copy).await.expect("installed")
        );
    }
    let prompt = config.join("input.gleam");
    let custom = r#"pub fn render(_data) { panic as "personal" }"#;
    fs::write(&prompt, custom).await.expect("edit");
    let repeat = eject(&home, "input").await;
    assert!(!repeat.status.success());
    assert_eq!(fs::read_to_string(prompt).await.expect("personal"), custom);
    fs::remove_dir_all(home).await.expect("cleanup");
}
