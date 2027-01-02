#![recursion_limit = "256"]

#[path = "utils/blocks.rs"]
mod blocks;
#[path = "utils/drafts.rs"]
mod drafts;
#[path = "utils/feedback.rs"]
mod feedback;
#[path = "utils/interface.rs"]
mod interface;
#[path = "utils/selection.rs"]
mod selection;
#[path = "utils/statusline.rs"]
mod statusline;
#[path = "utils/traffic.rs"]
mod traffic;

use crossterm::event;
use pank::{chat, editor, session, terminal, ui};
use ratatui::backend;
use std::path;

type Display = ratatui::Terminal<backend::TestBackend>;

struct View {
    display: Display,
    screen: terminal::Screen,
}

fn display(width: u16, height: u16) -> Display {
    let backend = backend::TestBackend::new(width, height);
    ratatui::Terminal::new(backend).expect("terminal")
}

fn frame(display: &Display) -> String {
    let buffer = display.backend().buffer();
    let width = usize::from(buffer.area.width);
    buffer
        .content()
        .chunks(width)
        .map(|row| {
            let line = row
                .iter()
                .map(ratatui::buffer::Cell::symbol)
                .collect::<String>();
            line.trim_end().to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn key(code: event::KeyCode, modifiers: event::KeyModifiers) -> event::Event {
    let key = event::KeyEvent::new(code, modifiers);
    event::Event::Key(key)
}

fn ctrl(letter: char) -> event::Event {
    let code = event::KeyCode::Char(letter);
    key(code, event::KeyModifiers::CONTROL)
}

fn press(code: event::KeyCode) -> event::Event {
    key(code, event::KeyModifiers::NONE)
}

fn paste(text: &str) -> event::Event {
    let content = text.to_owned();
    event::Event::Paste(content)
}

async fn view() -> View {
    let extensions = path::Path::new("tests/utils");
    let executable = env!("CARGO_BIN_EXE_pank").as_ref();
    let screen = terminal::new_screen(executable, extensions, None)
        .await
        .expect("screen");
    let display = display(160, 36);
    View { display, screen }
}

fn draw(view: &mut View) -> String {
    tokio::task::block_in_place(|| {
        let runtime = tokio::runtime::Handle::current();
        let rendered = interface::settle(view, |_| true);
        let frame = Box::pin(rendered);
        runtime.block_on(frame)
    })
}

fn draw_frame(view: &mut View) -> String {
    let previous = view.display.get_frame().count();
    terminal::draw(&mut view.display, &mut view.screen, false).expect("draw");
    assert!(view.display.get_frame().count() > previous);
    frame(&view.display)
}

fn input(view: &mut View, event: event::Event) -> (ui::Effect, String) {
    let message = terminal::translate(&mut view.screen, event).expect("binding");
    let command = terminal::update(&mut view.screen, message);
    let text = draw(view);
    (command, text)
}

fn shortcut(view: &mut View, letter: char) -> String {
    let event = ctrl(letter);
    input(view, event).1
}

fn escape(view: &mut View) -> (ui::Effect, String) {
    let event = press(event::KeyCode::Esc);
    input(view, event)
}

fn submit(view: &mut View, text: &str) -> ui::Effect {
    let content = paste(text);
    input(view, content);
    let enter = press(event::KeyCode::Enter);
    input(view, enter).0
}

fn update(view: &mut View, delta: chat::Update) {
    let event = session::Event::Update(delta);
    let message = ui::Message::Agent(event);
    terminal::update(&mut view.screen, message);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn statusline_layouts() {
    let layouts = statusline::layouts();
    Box::pin(layouts).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn standalone_statusline() {
    let standalone = statusline::standalone();
    Box::pin(standalone).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn long_messages_show_every_word() {
    drafts::wrapping().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn message_delivery_states() {
    drafts::delivery().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn accepted_failures_stay_visible() {
    let failure = drafts::accepted_failure();
    Box::pin(failure).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn multiline_drafts() {
    drafts::editing().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn mouse_selection() {
    selection::copy().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn mouse_selection_survives_layout_changes() {
    selection::interruptions().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn mouse_selection_keeps_indentation() {
    selection::indentation().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn streaming_navigation() {
    let mut view = view().await;
    let submission = submit(&mut view, "submit");
    assert!(
        matches!(submission,ui::Effect::Dispatch(editor::Action::Submit(text)) if text=="submit")
    );
    let provider = pank::provider::preset("codex/gpt-6.3-astra:medium").expect("provider");
    let begin = ui::Message::Begin(&provider);
    terminal::update(&mut view.screen, begin);
    let steering = submit(&mut view, "steer");
    assert!(matches!(steering,ui::Effect::Dispatch(editor::Action::Steer(text)) if text=="steer"));
    let draft = paste("draft");
    input(&mut view, draft);
    let navigation = traffic::run(view);
    Box::pin(navigation).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn gleam_blocks() {
    let blocks = blocks::compose();
    Box::pin(blocks).await;
    let scrolling = blocks::scroll();
    Box::pin(scrolling).await;
    let stateful = blocks::stateful();
    Box::pin(stateful).await;
    let hidden = blocks::hidden();
    Box::pin(hidden).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn scrolling_reaches_every_line() {
    let reachable = blocks::reachable();
    Box::pin(reachable).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn scroll_anchors_survive_layout_changes() {
    let anchored = blocks::anchored();
    Box::pin(anchored).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn oversized_feedback() {
    let oversized = feedback::oversized();
    Box::pin(oversized).await;
}

#[tokio::test]
async fn malformed_startup_layouts() {
    let startup = feedback::startup();
    Box::pin(startup).await;
}

#[tokio::test]
async fn renderer_error_causes() {
    let causes = feedback::causes();
    Box::pin(causes).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_commands() {
    interface::commands("local_commands", false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn session_commands() {
    interface::commands("session_commands", true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn worker_views() {
    interface::workers().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn job_views() {
    let jobs = interface::jobs();
    Box::pin(jobs).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn replay() {
    let mut view = view().await;
    let items: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("fixtures/checkpoint.json")).expect("checkpoint");
    let message = ui::Message::Replay(&items, "developer");
    terminal::update(&mut view.screen, message);
    let history = ui::Message::ToolHistory(&items);
    terminal::update(&mut view.screen, history);
    let read = pank::operation::Operation::Settled {
        elapsed: std::time::Duration::ZERO,
        finished: None,
        invocation: None,
        outcome: pank::operation::Outcome::Success,
    };
    let reads = [(0, read.clone()), (1, read)].into();
    let calls = [("code".to_owned(), reads)].into();
    let operations = ui::Message::ToolOperations(&calls);
    terminal::update(&mut view.screen, operations);
    let text = draw(&mut view);
    for expected in [
        "  \u{2022} test\n  \u{2502} testing\n\n  something checkpoint marker\n\n\n\n  Use main\n  rust\n  fn main() { let n = 42; }",
        "build \u{2502} ok",
        "\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{253c}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}",
        "  \u{2022} docs \u{2192} https://example.org",
    ] {
        assert!(text.contains(expected), "{text}");
    }
    for hidden in ["private-worker-result", "You:", "Resumed conversation"] {
        assert!(!text.contains(hidden));
    }
    for letter in ['1', 'o'] {
        let tools = shortcut(&mut view, letter);
        for expected in ["bash  pwd", "src/chat.rs", "src/jobs.rs", "codemode"] {
            assert!(tools.contains(expected), "{expected}: {tools}");
        }
        for detail in [
            "(define (run chat jobs)",
            "(string-append chat jobs))",
            "saved-command-output",
            "scheme-output",
        ] {
            assert_eq!(tools.contains(detail), letter == 'o', "{detail}: {tools}");
        }
    }
}
