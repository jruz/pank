use crossterm::event;
use pank::{terminal, ui};

fn mouse(
    view: &mut super::View,
    kind: event::MouseEventKind,
    x: u16,
    y: u16,
    modifiers: event::KeyModifiers,
) -> (ui::Effect, String) {
    let mouse = event::MouseEvent {
        kind,
        column: x,
        row: y,
        modifiers,
    };
    let input = event::Event::Mouse(mouse);
    super::input(view, input)
}

pub async fn copy() {
    let mut view = super::view().await;
    let expected = "alpha \u{754c}\u{1f469}\u{200d}\u{1f4bb} omega\nbeta";
    let user = ui::Message::User(expected);
    terminal::update(&mut view.screen, user);
    let draft = super::paste("draft");
    super::input(&mut view, draft);
    let initial = super::draw(&mut view);
    let row = initial
        .lines()
        .position(|line| line.contains("alpha"))
        .expect("user row");
    let y = u16::try_from(row).expect("row fits");
    let left = event::MouseButton::Left;
    let down = event::MouseEventKind::Down(left);
    let drag = event::MouseEventKind::Drag(left);
    let up = event::MouseEventKind::Up(left);
    let modifiers = event::KeyModifiers::NONE;
    mouse(&mut view, down, 2, y, modifiers);
    let streamed = "streamed during selection".to_owned();
    super::update(&mut view, pank::chat::Update::MessageStart);
    let notice = pank::chat::Update::MessageUpdate(streamed);
    super::update(&mut view, notice);
    super::update(&mut view, pank::chat::Update::MessageEnd);
    mouse(&mut view, drag, 80, y + 1, modifiers);
    let (forward, copied) = mouse(&mut view, up, 80, y + 1, modifiers);
    assert!(matches!(forward, ui::Effect::Copy(text) if text == expected));
    assert!(copied.contains("Selection sent to the terminal clipboard"));
    assert!(copied.contains("streamed during selection"));
    assert!(copied.contains("draft"));
    let settled = super::draw(&mut view);
    assert!(settled.contains("Selection sent to the terminal clipboard"));
    let (repeated, _) = mouse(&mut view, up, 80, y + 1, modifiers);
    assert!(matches!(repeated, ui::Effect::None));
    mouse(&mut view, down, 80, y + 1, modifiers);
    let (reverse, _) = mouse(&mut view, up, 2, y, modifiers);
    assert!(matches!(reverse, ui::Effect::Copy(text) if text == expected));
    let shifted = event::KeyModifiers::SHIFT;
    mouse(&mut view, down, 2, y, shifted);
    let (native, _) = mouse(&mut view, up, 80, y + 1, shifted);
    assert!(matches!(native, ui::Effect::None));
    mouse(&mut view, down, 2, y, modifiers);
    mouse(&mut view, drag, 80, y + 1, modifiers);
    let (cancelled, _) = mouse(&mut view, up, 80, y + 1, shifted);
    assert!(matches!(cancelled, ui::Effect::None));
    let resumption = "streamed after cancel".to_owned();
    super::update(&mut view, pank::chat::Update::MessageStart);
    let late = pank::chat::Update::MessageUpdate(resumption);
    super::update(&mut view, late);
    super::update(&mut view, pank::chat::Update::MessageEnd);
    let resumed = super::draw(&mut view);
    assert!(resumed.contains("streamed after cancel"));
    let expired = ui::Message::CopyExpired;
    terminal::update(&mut view.screen, expired);
    mouse(&mut view, down, 2, y, modifiers);
    view.display.backend_mut().resize(40, 12);
    let resize = event::Event::Resize(40, 12);
    super::input(&mut view, resize);
    let (resized, final_frame) = mouse(&mut view, up, 39, 3, modifiers);
    assert!(matches!(resized, ui::Effect::None));
    assert!(final_frame.contains("draft"));
    assert!(!final_frame.contains("Selection sent to the terminal clipboard"));
}

pub async fn interruptions() {
    let mut view = super::view().await;
    let expected = "alpha\nbeta";
    let user = ui::Message::User(expected);
    terminal::update(&mut view.screen, user);
    let initial = super::draw(&mut view);
    let row = initial
        .lines()
        .position(|line| line.contains("alpha"))
        .expect("user row");
    let y = u16::try_from(row).expect("row fits");
    let left = event::MouseButton::Left;
    let down = event::MouseEventKind::Down(left);
    let drag = event::MouseEventKind::Drag(left);
    let up = event::MouseEventKind::Up(left);
    let modifiers = event::KeyModifiers::NONE;
    mouse(&mut view, down, 0, y, modifiers);
    mouse(&mut view, drag, 80, y + 1, modifiers);
    let provider = pank::provider::preset("codex/gpt-6.3-astra:medium").expect("provider");
    let begin = ui::Message::Begin(&provider);
    terminal::update(&mut view.screen, begin);
    let started = super::draw(&mut view);
    assert!(!started.contains("Working"));
    let draft = super::paste("one\ntwo\nthree");
    super::input(&mut view, draft);
    let (copy, _) = mouse(&mut view, up, 80, y + 1, modifiers);
    assert!(matches!(copy, ui::Effect::Copy(text) if text == expected));
    mouse(&mut view, down, 0, y, modifiers);
    let letter = event::KeyCode::Char('m');
    let toggle = super::key(letter, event::KeyModifiers::ALT);
    let (native, _) = super::input(&mut view, toggle);
    assert!(matches!(native, ui::Effect::Mouse(true)));
    let streamed = "streamed after toggle".to_owned();
    super::update(&mut view, pank::chat::Update::MessageStart);
    let notice = pank::chat::Update::MessageUpdate(streamed);
    super::update(&mut view, notice);
    super::update(&mut view, pank::chat::Update::MessageEnd);
    let resumed = super::draw(&mut view);
    assert!(resumed.contains("streamed after toggle"));
}

pub async fn indentation() {
    let mut view = super::view().await;
    let message = "```\nfn main() {\n    let n = 1;\n}\n```";
    let user = ui::Message::User(message);
    terminal::update(&mut view.screen, user);
    let initial = super::draw(&mut view);
    let rows: Vec<&str> = initial.lines().collect();
    let first = rows
        .iter()
        .position(|line| line.contains("fn main"))
        .expect("code row");
    let last = first + 2;
    let closing = rows.get(last).map(|row| row.trim());
    assert_eq!(closing, Some("}"));
    let top = u16::try_from(first).expect("row fits");
    let bottom = u16::try_from(last).expect("row fits");
    let left = event::MouseButton::Left;
    let down = event::MouseEventKind::Down(left);
    let up = event::MouseEventKind::Up(left);
    let modifiers = event::KeyModifiers::NONE;
    mouse(&mut view, down, 0, top, modifiers);
    let (copy, _) = mouse(&mut view, up, 80, bottom, modifiers);
    let expected = "fn main() {\n    let n = 1;\n}";
    assert!(matches!(copy, ui::Effect::Copy(text) if text == expected));
    let nested = "    let n = 1;\n}";
    for column in 0..=5 {
        mouse(&mut view, down, column, top + 1, modifiers);
        let (partial, _) = mouse(&mut view, up, 80, bottom, modifiers);
        assert!(matches!(partial, ui::Effect::Copy(text) if text == nested));
    }
    let middle = rows
        .get(first + 1)
        .and_then(|row| row.find("n = 1"))
        .expect("code column");
    let inside = u16::try_from(middle).expect("column fits");
    mouse(&mut view, down, inside, top + 1, modifiers);
    let (trimmed, _) = mouse(&mut view, up, 80, bottom, modifiers);
    assert!(matches!(trimmed, ui::Effect::Copy(text) if text == "n = 1;\n}"));
    let name = rows
        .get(first)
        .and_then(|row| row.find("main"))
        .expect("name column");
    let start = u16::try_from(name).expect("column fits");
    mouse(&mut view, down, start, top, modifiers);
    let (below, _) = mouse(&mut view, up, 80, top + 1, modifiers);
    assert!(matches!(below, ui::Effect::Copy(text) if text == "main() {\n    let n = 1;"));
}
