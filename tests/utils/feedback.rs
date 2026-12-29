use crossterm::event;
use pank::{terminal, ui};
use tokio::fs;

fn alt(view: &mut super::View, code: event::KeyCode) -> String {
    let key = super::key(code, event::KeyModifiers::ALT);
    super::input(view, key).1
}

fn wheel(view: &mut super::View, kind: event::MouseEventKind, row: usize) -> String {
    let mouse = event::MouseEvent {
        kind,
        column: 2,
        row: u16::try_from(row).expect("row"),
        modifiers: event::KeyModifiers::NONE,
    };
    let scroll = event::Event::Mouse(mouse);
    super::input(view, scroll).1
}

fn accessible(frame: &str) {
    for marker in ["oversized-draft", "codex/"] {
        assert!(frame.contains(marker), "{frame}");
    }
}

pub async fn oversized() {
    let mut view = super::view().await;
    view.display = super::display(100, 24);
    let text = "transcript-marker".to_owned();
    super::update(&mut view, pank::chat::Update::MessageStart);
    let answer = pank::chat::Update::MessageUpdate(text);
    super::update(&mut view, answer);
    super::update(&mut view, pank::chat::Update::MessageEnd);
    let draft = super::paste("oversized-draft");
    super::input(&mut view, draft);
    let rows: std::ops::Range<usize> = 0..40;
    let report = rows
        .map(|index| format!("report-{index:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    let feedback = ui::Message::Feedback(&report);
    terminal::update(&mut view.screen, feedback);
    let first = super::draw(&mut view);
    accessible(&first);
    assert!(first.contains("transcript-marker"), "{first}");
    assert_eq!(first.matches("report-").count(), 9, "{first}");
    assert!(first.contains("report-00") && first.contains("\u{2193} 31"));
    let pages: usize = 5;
    for _ in 0..pages {
        alt(&mut view, event::KeyCode::PageDown);
    }
    let last = super::draw(&mut view);
    accessible(&last);
    assert!(last.contains("report-39") && last.contains("transcript-marker"));
    let row = last
        .lines()
        .position(|line| line.contains("report-35"))
        .expect("messages row");
    let raised = wheel(&mut view, event::MouseEventKind::ScrollUp, row);
    assert!(raised.contains("report-30") && !raised.contains("report-39"));
    let lowered = wheel(&mut view, event::MouseEventKind::ScrollDown, row);
    assert_eq!(lowered, last);
    for height in [6, 8, 12] {
        view.display = super::display(100, height);
        let compact = super::draw(&mut view);
        accessible(&compact);
    }
    view.display = super::display(100, 24);
    let interrupt = super::shortcut(&mut view, 'c');
    assert!(interrupt.contains("Press Ctrl-C again to exit"));
}

pub async fn startup() {
    let process = std::process::id();
    let name = format!("pank-startup-layout-{process}");
    let root = std::env::temp_dir().join(name);
    fs::create_dir(&root).await.expect("extension directory");
    let layout = root.join("layout.gleam");
    let cases = [
        ("pub fn render(", "Layout error: "),
        (
            "pub fn render(_size) { panic as \"load-sentinel-cause\" }",
            "load-sentinel-cause",
        ),
        (
            "import pank/layout as l
pub fn render(_size) { l.Layout(1, 1, 0, []) }",
            "Expected exactly one visible fill block",
        ),
    ];
    for (source, cause) in cases {
        fs::write(&layout, source).await.expect("malformed layout");
        let executable = env!("CARGO_BIN_EXE_pank").as_ref();
        let result = terminal::new_screen(executable, &root, None).await;
        let error = result.map(drop).expect_err("malformed layout was accepted");
        let reason = error.to_string();
        assert!(reason.contains(cause), "{reason}");
        let bundled = pank::modules::source(pank::modules::Extension::Layout);
        let repaired = bundled.replace("l.Limit(10), 1", "l.Limit(10), 3");
        fs::write(&layout, repaired).await.expect("repaired layout");
        let screen = terminal::new_screen(executable, &root, None)
            .await
            .expect("repaired screen");
        let display = super::display(160, 30);
        let mut view = super::View { display, screen };
        repair(&mut view).await;
    }
    fs::remove_dir_all(root).await.expect("cleanup");
}

async fn repair(view: &mut super::View) {
    let feedback = ui::Message::Feedback("repair-marker");
    terminal::update(&mut view.screen, feedback);
    let repaired = super::interface::settle(view, |frame| !frame.contains("Layout error")).await;
    assert!(repaired.contains("repair-marker"), "{repaired}");
}

pub async fn causes() {
    let process = std::process::id();
    let name = format!("pank-renderer-causes-{process}");
    let root = std::env::temp_dir().join(name);
    fs::create_dir(&root).await.expect("extension directory");
    let executable = env!("CARGO_BIN_EXE_pank").as_ref();
    let screen = terminal::new_screen(executable, &root, None)
        .await
        .expect("screen");
    let display = super::display(160, 36);
    let mut view = super::View { display, screen };
    let cases = [
        (
            "statusline.gleam",
            "pub fn render(_data) { panic as \"status-sentinel-cause\" }",
            "status-sentinel-cause",
        ),
        (
            "theme.gleam",
            "pub fn render() { \"red\" }",
            "Type mismatch",
        ),
        (
            "input.gleam",
            r#"pub fn render(_data, _contains) { panic as "input-sentinel-cause" }"#,
            "input-sentinel-cause",
        ),
    ];
    for (extension, source, cause) in cases {
        let file = root.join(extension);
        fs::write(file, source).await.expect("broken renderer");
        super::interface::reload(&mut view, cause).await;
    }
    fs::remove_dir_all(root).await.expect("cleanup");
}
