use pank::{terminal, ui};
use tokio::fs;

const REORDERED: &str = r#"import pank/layout as l
pub fn render(_viewport: l.Viewport) -> l.Layout { l.Layout(1, 1, 0, [
  l.Block("statusline", l.Auto, 0, True),
  l.Block("conversation", l.Fill, 0, True),
  l.Block("custom", l.Auto, 1, True),
  l.Block("messages", l.Auto, 1, True),
  l.Block("activityline", l.Auto, 4, False),
  l.Block("hidden", l.Auto, 7, False),
  l.Block("empty", l.Auto, 7, True),
  l.Block("input", l.Auto, 0, True)
]) }"#;
const ANCHORED: &str = r#"import pank/layout as l
pub fn render(_viewport: l.Viewport) -> l.Layout { l.Layout(1, 1, 0, [
  l.Block("input", l.Auto, 0, True),
  l.Block("custom", l.Auto, 0, True),
  l.Block("conversation", l.Fill, 0, True),
  l.Block("messages", l.Limit(4), 1, True),
  l.Block("statusline", l.Auto, 0, True)
]) }"#;
const RESPONSIVE: &str = r#"import pank/layout as l
pub fn render(viewport: l.Viewport) -> l.Layout {
 let gap = case viewport { l.Initial -> 0
 l.Resized(size) -> size.width % 2 }
 l.Layout(1, 1, 0, [
  l.Block("conversation", l.Fill, 0, True),
  l.Block("messages", l.Auto, 0, True),
  l.Block("custom", l.Auto, 0, True),
  l.Block("input", l.Auto, gap, True),
  l.Block("statusline", l.Auto, 0, True)
]) }"#;
const UNSUPPORTED: &str = r#"import pank/layout as l
pub fn render(_viewport: l.Viewport) -> l.Layout { l.Layout(1, 1, 0, [
  l.Block("conversation", l.Auto, 0, True),
  l.Block("custom", l.Fill, 0, True),
  l.Block("messages", l.Auto, 0, True),
  l.Block("input", l.Auto, 0, True)
]) }"#;
const HIDDEN: &str = r#"import pank/layout as l
pub fn render(_viewport: l.Viewport) -> l.Layout { l.Layout(1, 1, 0, [
  l.Block("conversation", l.Fill, 0, False),
  l.Block("messages", l.Auto, 0, False),
  l.Block("activityline", l.Auto, 0, False),
  l.Block("input", l.Auto, 0, False),
  l.Block("statusline", l.Auto, 0, False),
  l.Block("probe", l.Fill, 0, True)
]) }"#;
fn row(frame: &str, marker: &str) -> usize {
    frame
        .lines()
        .position(|line| line.contains(marker))
        .expect(marker)
}

fn assistant(view: &mut super::View, body: &str) {
    let text = body.to_owned();
    super::update(view, pank::chat::Update::MessageStart);
    let delta = pank::chat::Update::MessageUpdate(text);
    super::update(view, delta);
    super::update(view, pank::chat::Update::MessageEnd);
}

pub async fn compose() {
    let process = std::process::id();
    let name = format!("pank-blocks-{process}");
    let root = std::env::temp_dir().join(name);
    fs::create_dir(&root).await.expect("extension directory");
    let executable = env!("CARGO_BIN_EXE_pank").as_ref();
    let screen = terminal::new_screen(executable, &root, None)
        .await
        .expect("screen");
    let display = super::display(100, 30);
    let mut view = super::View { display, screen };
    assistant(&mut view, "transcript-marker");
    let feedback = ui::Message::Feedback("feedback-marker");
    terminal::update(&mut view.screen, feedback);
    let paste = super::paste("draft-marker");
    super::input(&mut view, paste);
    let activity = root.join("activityline.gleam");
    fs::write(
        activity,
        r#"import pank/chat as c
pub fn render(_data) { c.ActivityOutput(1, [c.Text("activity-marker")]) }"#,
    )
    .await
    .expect("activity renderer");
    let ordered = super::interface::reload(&mut view, "activity-marker").await;
    let order = [
        "transcript-marker",
        "feedback-marker",
        "activity-marker",
        "draft-marker",
        "codex/",
    ];
    let positions = order.map(|marker| row(&ordered, marker));
    assert!(
        positions
            .windows(2)
            .all(|pair| matches!(pair, [before, after] if before < after)),
        "{ordered}"
    );
    let custom = root.join("custom.gleam");
    fs::write(
        &custom,
        r#"import pank/panel as p
pub fn subscriptions() -> List(String) { [] }
pub fn render(_data: p.Snapshot) -> List(List(p.Span)) { [[p.Plain("custom-first")],[p.Plain("custom-second")]] }"#,
    )
    .await
    .expect("custom renderer");
    let empty = root.join("empty.gleam");
    let blank = pank::modules::source(pank::modules::Extension::Block);
    fs::write(empty, blank).await.expect("empty renderer");
    let hidden = root.join("hidden.gleam");
    fs::write(
        hidden,
        "pub fn subscriptions() -> List(String) { [] }
pub fn render(_data) { panic as \"hidden block evaluated\" }",
    )
    .await
    .expect("hidden renderer");
    let layout = root.join("layout.gleam");
    fs::write(layout, REORDERED).await.expect("layout renderer");
    let rearranged = super::interface::reload(&mut view, "custom-second").await;
    assert_eq!(row(&rearranged, "codex/"), 0, "{rearranged}");
    assert!(!rearranged.contains("activity-marker"));
    assert!(row(&rearranged, "transcript-marker") < row(&rearranged, "custom-first"));
    assert_eq!(
        row(&rearranged, "custom-second"),
        row(&rearranged, "custom-first") + 1
    );
    assert_eq!(
        row(&rearranged, "draft-marker"),
        row(&rearranged, "feedback-marker") + 2,
        "{rearranged}"
    );
    let clear = ui::Message::Feedback("");
    terminal::update(&mut view.screen, clear);
    let cleared = super::draw(&mut view);
    assert_eq!(
        row(&cleared, "draft-marker"),
        row(&cleared, "custom-second") + 2,
        "{cleared}"
    );
    fs::write(
        custom,
        r#"import pank/panel as p
pub fn subscriptions() -> List(String) { [] }
pub fn render(_data: p.Snapshot) -> List(List(p.Span)) { [[p.Plain("replaced-marker")]] }"#,
    )
    .await
    .expect("replace custom renderer");
    let replaced = super::interface::reload(&mut view, "replaced-marker").await;
    assert!(!replaced.contains("custom-first"));
    assert!(replaced.contains("draft-marker"));
    assert!(!replaced.contains("Block error: hidden"), "{replaced}");
    reset(&mut view);
    fs::remove_dir_all(root).await.expect("cleanup");
}

fn reset(view: &mut super::View) {
    let feedback = ui::Message::Feedback("reset-visible");
    terminal::update(&mut view.screen, feedback);
    let before = super::draw(view);
    assert!(before.contains("reset-visible"), "{before}");
    terminal::update(&mut view.screen, ui::Message::Reset);
    let after = super::draw(view);
    assert!(!after.contains("reset-visible"), "{after}");
    assert!(!after.contains("transcript-marker"), "{after}");
}

pub async fn scroll() {
    let mut view = super::view().await;
    let messages: usize = 30;
    for index in 0..messages {
        let text = format!("history-{index:02}");
        let message = ui::Message::User(&text);
        terminal::update(&mut view.screen, message);
    }
    super::draw(&mut view);
    view.display.backend_mut().resize(100, 14);
    super::draw(&mut view);
    let pages: usize = 30;
    for _ in 0..pages {
        let page = super::press(crossterm::event::KeyCode::PageUp);
        super::input(&mut view, page);
    }
    let top = super::draw(&mut view);
    assert!(top.contains("history-00"), "{top}");
    view.display.backend_mut().resize(100, 200);
    super::draw(&mut view);
    view.display.backend_mut().resize(100, 14);
    let restored = super::draw(&mut view);
    assert!(restored.contains("history-00"), "{restored}");
    let steps: usize = 3;
    for _ in 0..steps {
        let page = super::press(crossterm::event::KeyCode::PageDown);
        super::input(&mut view, page);
    }
    let middle = super::draw(&mut view);
    let anchor = middle
        .lines()
        .find(|line| line.contains("history-"))
        .expect("middle anchor")
        .trim()
        .to_owned();
    assert_ne!(anchor, "history-00");
    view.display.backend_mut().resize(100, 200);
    super::draw(&mut view);
    view.display.backend_mut().resize(100, 14);
    let resumed = super::draw(&mut view);
    assert!(resumed.contains(&anchor), "{middle}\n{resumed}");
}

pub async fn reachable() {
    let mut view = super::view().await;
    view.display.backend_mut().resize(60, 16);
    let lines: usize = 90;
    let body = (0..lines)
        .map(|index| format!("line-{index:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    let question = ui::Message::User(&body);
    terminal::update(&mut view.screen, question);
    let answer = body.replace("line", "reply");
    super::update(&mut view, pank::chat::Update::MessageStart);
    let reply = pank::chat::Update::MessageUpdate(answer);
    super::update(&mut view, reply);
    super::update(&mut view, pank::chat::Update::MessageEnd);
    let initial = super::draw(&mut view);
    assert!(initial.contains("reply-00"), "{initial}");
    let bottom = super::key(
        crossterm::event::KeyCode::End,
        crossterm::event::KeyModifiers::CONTROL,
    );
    let last = super::input(&mut view, bottom).1;
    assert!(last.contains("reply-89"), "{last}");
    let keys = [
        crossterm::event::KeyCode::PageUp,
        crossterm::event::KeyCode::PageDown,
    ];
    for key in keys {
        let mut seen = super::draw(&mut view);
        for _ in 0..lines {
            let page = super::press(key);
            let shown = super::input(&mut view, page).1;
            seen.push_str(&shown);
        }
        for index in 0..lines {
            for speaker in ["line", "reply"] {
                let expected = format!("{speaker}-{index:02}");
                assert!(seen.contains(&expected), "{key:?} skipped {expected}");
            }
        }
    }
}

fn first_message(frame: &str) -> String {
    frame
        .lines()
        .find(|line| line.contains("history-"))
        .expect("visible history")
        .trim()
        .to_owned()
}

pub async fn anchored() {
    let process = std::process::id();
    let name = format!("pank-anchored-blocks-{process}");
    let root = std::env::temp_dir().join(name);
    fs::create_dir(&root).await.expect("extension directory");
    let executable = env!("CARGO_BIN_EXE_pank").as_ref();
    let screen = terminal::new_screen(executable, &root, None)
        .await
        .expect("screen");
    let display = super::display(100, 20);
    let mut view = super::View { display, screen };
    let messages: usize = 30;
    for index in 0..messages {
        let text = format!("history-{index:02}");
        let message = ui::Message::User(&text);
        terminal::update(&mut view.screen, message);
    }
    let paste = super::paste("anchored-draft");
    super::input(&mut view, paste);
    let page = super::press(crossterm::event::KeyCode::PageUp);
    let anchored = super::input(&mut view, page).1;
    let anchor = first_message(&anchored);
    for height in [60, 9, 200, 45] {
        view.display.backend_mut().resize(100, height);
        super::draw(&mut view);
    }
    view.display.backend_mut().resize(100, 20);
    let restored = super::draw(&mut view);
    assert_eq!(restored, anchored);
    let custom = root.join("custom.gleam");
    fs::write(
        custom,
        r#"import pank/panel as p
pub fn subscriptions() -> List(String) { [] }
pub fn render(_data: p.Snapshot) -> List(List(p.Span)) { [[p.Plain("custom-marker")]] }"#,
    )
    .await
    .expect("custom renderer");
    let layout = root.join("layout.gleam");
    let source = ANCHORED;
    fs::write(&layout, source).await.expect("reordered layout");
    let reordered = super::interface::reload(&mut view, "custom-marker").await;
    assert!(row(&reordered, "anchored-draft") < row(&reordered, "custom-marker"));
    assert_eq!(first_message(&reordered), anchor, "{reordered}");
    fs::remove_file(layout).await.expect("restore layout");
    let bundled = super::interface::settle(&mut view, |text| !text.contains("custom-marker")).await;
    assert_eq!(bundled, anchored);
    fs::remove_dir_all(root).await.expect("cleanup");
}

pub async fn stateful() {
    let process = std::process::id();
    let name = format!("pank-stateful-blocks-{process}");
    let root = std::env::temp_dir().join(name);
    fs::create_dir(&root).await.expect("extension directory");
    let executable = env!("CARGO_BIN_EXE_pank").as_ref();
    let screen = terminal::new_screen(executable, &root, None)
        .await
        .expect("screen");
    let display = super::display(100, 30);
    let mut view = super::View { display, screen };
    let paste = super::paste("stateful-draft");
    super::input(&mut view, paste);
    let custom = root.join("custom.gleam");
    fs::write(
        &custom,
        r#"import pank/panel as p
pub fn subscriptions() -> List(String) { [] }
pub fn render(_data: p.Snapshot) -> List(List(p.Span)) { [[p.Plain("counter-marker")]] }"#,
    )
    .await
    .expect("custom renderer");
    let layout = root.join("layout.gleam");
    let source = RESPONSIVE;
    fs::write(&layout, source).await.expect("stateful layout");
    super::interface::reload(&mut view, "counter-marker").await;
    let first = super::draw(&mut view);
    let second = super::draw(&mut view);
    let before = row(&first, "stateful-draft") - row(&first, "counter-marker");
    let after = row(&second, "stateful-draft") - row(&second, "counter-marker");
    assert_eq!(before, after, "{first}\n{second}");
    let unsupported = UNSUPPORTED;
    fs::write(layout, unsupported)
        .await
        .expect("unsupported layout");
    let rejected = super::interface::reload(&mut view, "Layout error").await;
    assert!(rejected.contains("stateful-draft"), "{rejected}");
    assert!(rejected.contains("counter-marker"), "{rejected}");
    fs::write(
        custom,
        r#"import pank/panel as p
pub fn subscriptions() -> List(String) { [] }
pub fn render(_data: p.Snapshot) -> List(List(p.Span)) { panic as "custom-sentinel-cause" }"#,
    )
    .await
    .expect("invalid custom renderer");
    let failed = super::interface::reload(&mut view, "custom-sentinel-cause").await;
    assert!(failed.contains("Block error: custom:"), "{failed}");
    fs::remove_dir_all(root).await.expect("cleanup");
}

pub async fn hidden() {
    let process = std::process::id();
    let directory_name = format!("pank-hidden-blocks-{process}");
    let root = std::env::temp_dir().join(directory_name);
    fs::create_dir(&root).await.expect("extension directory");
    let cases = [
        (
            "activityline",
            r#"pub fn render(_data) { c.ActivityOutput(1, [c.Text("fresh-activityline")]) }"#,
        ),
        (
            "conversation",
            r#"pub fn response(_width) { c.ResponseFrame(False,0,0,True) }
pub fn markdown(_blocks) { c.Text("fresh-conversation") }
pub fn footer(_minutes) { c.Empty }"#,
        ),
        (
            "messages",
            r#"pub fn render(_data) { [c.MessageRow("messages.hint", "fresh-messages")] }"#,
        ),
    ];
    let input = root.join("input.gleam");
    fs::write(
        &input,
        r#"pub fn render(_data) { panic as "hidden-input" }"#,
    )
    .await
    .expect("hidden input");
    let status = root.join("statusline.gleam");
    let hidden = "import pank/status as s
pub fn render(data: s.Status) -> s.Rows { render(data) }";
    fs::write(&status, hidden).await.expect("hidden statusline");
    for (name, _) in cases {
        let file = format!("{name}.gleam");
        let path = root.join(file);
        fs::write(
            path,
            r#"pub fn render(_data) { panic as "hidden renderer executed" }"#,
        )
        .await
        .expect("hidden renderer");
    }
    let layout = root.join("layout.gleam");
    fs::write(&layout, HIDDEN).await.expect("hidden layout");
    let probe = root.join("probe.gleam");
    let first = r#"import pank/panel as p
pub fn subscriptions() -> List(String) { [] }
pub fn render(_data: p.Snapshot) -> List(List(p.Span)) { [[p.Plain("visible-probe-one")]] }"#;
    fs::write(&probe, first).await.expect("probe renderer");
    let executable = env!("CARGO_BIN_EXE_pank").as_ref();
    let screen = terminal::new_screen(executable, &root, None)
        .await
        .expect("screen");
    let display = super::display(100, 30);
    let mut view = super::View { display, screen };
    let paste = super::paste("hidden-draft");
    super::input(&mut view, paste);
    super::interface::reload(&mut view, "visible-probe-one").await;
    fs::write(
        probe,
        r#"import pank/panel as p
pub fn subscriptions() -> List(String) { [] }
pub fn render(_data: p.Snapshot) -> List(List(p.Span)) { [[p.Plain("visible-probe-two")]] }"#,
    )
    .await
    .expect("updated probe renderer");
    super::interface::reload(&mut view, "visible-probe-two").await;
    let fresh = r#"import pank/status as s
pub fn render(_data: s.Status) -> s.Rows { [[s.Remaining("fresh-statusline", "")]] }"#;
    fs::write(status, fresh).await.expect("visible statusline");
    let bundled_input = pank::modules::source(pank::modules::Extension::Input);
    let prompt = bundled_input.replace(r#"prefix: """#, r#"prefix: "fresh-input ""#);
    fs::write(input, prompt).await.expect("visible input");
    for (name, body) in cases {
        let code = format!("import pank/chat as c\n{body}");
        let file = format!("{name}.gleam");
        let path = root.join(file);
        fs::write(path, code).await.expect("visible renderer");
    }
    assistant(&mut view, "body");
    let bundled = pank::modules::source(pank::modules::Extension::Layout);
    fs::write(layout, bundled).await.expect("visible layout");
    for (name, _) in cases {
        let marker = format!("fresh-{name}");
        super::interface::reload(&mut view, &marker).await;
    }
    super::interface::reload(&mut view, "fresh-input").await;
    super::interface::reload(&mut view, "fresh-statusline").await;
    let visible = super::draw(&mut view);
    assert!(visible.contains("hidden-draft"), "{visible}");
    assert!(!visible.contains("unexpected-"), "{visible}");
    fs::remove_dir_all(root).await.expect("cleanup");
}
