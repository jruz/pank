use crossterm::event;
use pank::{chat, editor, orchestration, roles, session, terminal, ui};

fn pending(view: &super::View, text: &str) -> bool {
    let buffer = view.display.backend().buffer();
    let width = usize::from(buffer.area.width);
    let row = buffer
        .content()
        .chunks(width)
        .find(|row| {
            let line = row
                .iter()
                .map(ratatui::buffer::Cell::symbol)
                .collect::<String>();
            line.contains(text)
        })
        .expect(text);
    row.iter()
        .filter(|cell| !cell.symbol().trim().is_empty())
        .all(|cell| {
            let muted = cell.fg == ratatui::style::Color::Rgb(161, 161, 161);
            muted && cell.modifier.contains(ratatui::style::Modifier::ITALIC)
        })
}

pub async fn delivery() {
    let mut view = super::view().await;
    let sending = ui::Message::Sending("**first** `code`");
    terminal::update(&mut view.screen, sending);
    let queued = ui::Message::Queue("second");
    terminal::update(&mut view.screen, queued);
    let waiting = super::draw(&mut view);
    assert!(pending(&view, "first") && pending(&view, "second"));
    assert!(!waiting.contains("Sending") && !waiting.contains("Queued"));
    super::update(&mut view, chat::Update::Accepted);
    let accepted = super::draw(&mut view);
    assert_eq!(accepted, waiting);
    assert!(!pending(&view, "first") && pending(&view, "second"));
    terminal::update(&mut view.screen, ui::Message::Reset);
    assert!(super::draw(&mut view).contains("second"));
    assert!(pending(&view, "second"));
    let message = "second".to_owned();
    let steered = chat::Update::Steered(message);
    super::update(&mut view, steered);
    let taken = super::draw(&mut view);
    assert_eq!(taken.matches("second").count(), 1);
    assert!(pending(&view, "second"));
    let reason = "connection refused".to_owned();
    let failed = ui::Message::SendFailed(reason);
    terminal::update(&mut view.screen, failed);
    let shown = super::draw(&mut view);
    assert!(shown.contains("Not delivered: connection refused"));
    assert!(!pending(&view, "second"));
}

pub async fn accepted_failure() {
    let client = reqwest::Client::new();
    let directory = std::path::Path::new("extensions");
    let roles = roles::Roles::new();
    let window = std::num::NonZeroU32::new(272_000).expect("window");
    let parent =
        orchestration::parent(roles, window, &client, None, directory, directory).expect("parent");
    let mut view = super::view().await;
    for _ in 0_u8..40 {
        terminal::update(&mut view.screen, ui::Message::Reset);
        let sending = ui::Message::Sending("accepted message");
        terminal::update(&mut view.screen, sending);
        let mut execution = session::execution(false);
        let mut turn = session::stream(&parent, &execution, |channels| async move {
            channels.updates.send(chat::Update::Accepted).await?;
            Err(chat::Error::Interrupted)
        });
        let display = &mut view.display;
        let mut render =
            |screen: &mut terminal::Screen, loading| terminal::draw(display, screen, loading);
        let mut input = futures_util::stream::pending();
        let outcome = terminal::present(
            &mut render,
            &mut view.screen,
            &mut input,
            &mut turn,
            &mut execution,
            tokio::sync::mpsc::channel(1).1,
        )
        .await
        .expect("presentation");
        assert!(matches!(outcome, ui::TurnOutcome::Failed));
        let screen = &mut view.screen;
        session::close(turn, |delta| {
            let event = session::Event::Update(delta);
            let message = ui::Message::Agent(event);
            terminal::update(screen, message);
        })
        .await;
        let shown = super::draw(&mut view);
        assert!(
            shown.contains("[error: Stream ended before completion]"),
            "{shown}"
        );
        assert!(
            !shown.contains("Not delivered") && !shown.contains("Sending"),
            "{shown}"
        );
    }
}

fn letters(text: &str) -> String {
    text.chars().filter(|ch| ch.is_alphanumeric()).collect()
}

fn restore(view: &mut super::View, text: &str) {
    let draft = text.to_owned();
    let message = ui::Message::Restore(draft);
    terminal::update(&mut view.screen, message);
}

pub async fn wrapping() {
    let mut view = super::view().await;
    for width in [40, 61, 80, 120] {
        view.display = super::display(width, 36);
        for count in 1..70 {
            let words = ["then", "a", "message", "it's"]
                .into_iter()
                .cycle()
                .take(count)
                .collect::<Vec<_>>()
                .join(" ");
            let message = format!("{words} commit");
            let expected = letters(&message);
            let reset = ui::Message::Reset;
            terminal::update(&mut view.screen, reset);
            restore(&mut view, &message);
            let drafted = super::draw(&mut view);
            assert!(letters(&drafted).contains(&expected), "{drafted}");
            restore(&mut view, "");
            let user = ui::Message::User(&message);
            terminal::update(&mut view.screen, user);
            let sent = super::draw(&mut view);
            assert!(letters(&sent).contains(&expected), "{sent}");
        }
    }
}

fn alt(view: &mut super::View, letter: char) {
    let code = event::KeyCode::Char(letter);
    let key = super::key(code, event::KeyModifiers::ALT);
    super::input(view, key);
}

fn press(view: &mut super::View, code: event::KeyCode) {
    let key = super::press(code);
    super::input(view, key);
}

fn submitted(effect: ui::Effect) -> Option<String> {
    if let ui::Effect::Dispatch(editor::Action::Submit(text)) = effect {
        return Some(text);
    }
    None
}

fn expect(view: &mut super::View, expected: &str) {
    let mark = super::paste("~");
    super::input(view, mark);
    let enter = super::press(event::KeyCode::Enter);
    let (effect, _) = super::input(view, enter);
    assert_eq!(submitted(effect).as_deref(), Some(expected));
}

pub async fn editing() {
    use event::KeyCode::{Down, Left, Up};
    let mut view = super::view().await;
    let draft = "alpha beta\nx\ngamma delta";
    restore(&mut view, draft);
    super::draw(&mut view);
    press(&mut view, Up);
    press(&mut view, Up);
    expect(&mut view, "alpha beta~\nx\ngamma delta");
    restore(&mut view, draft);
    super::draw(&mut view);
    for _ in 0_u8..3 {
        press(&mut view, Left);
    }
    for code in [Up, Up, Down, Down] {
        press(&mut view, code);
    }
    expect(&mut view, "alpha beta\nx\ngamma de~lta");
    for (letter, remaining) in [
        ('a', "one two\n~three, four"),
        ('w', "one two\nthree, ~"),
        ('u', "one two\n~"),
    ] {
        restore(&mut view, "one two\nthree, four");
        super::shortcut(&mut view, letter);
        expect(&mut view, remaining);
    }
    for letter in ['w', 'u'] {
        restore(
            &mut view,
            "one two\nthree, \u{754c}\u{1f469}\u{200d}\u{1f4bb}",
        );
        super::shortcut(&mut view, letter);
        super::shortcut(&mut view, 'y');
        expect(
            &mut view,
            "one two\nthree, \u{754c}\u{1f469}\u{200d}\u{1f4bb}~",
        );
    }
    restore(&mut view, "one two");
    super::shortcut(&mut view, 'a');
    super::shortcut(&mut view, 'k');
    super::shortcut(&mut view, 'y');
    expect(&mut view, "one two~");
    restore(&mut view, "one two");
    super::shortcut(&mut view, 'a');
    alt(&mut view, 'f');
    expect(&mut view, "one~ two");
    restore(&mut view, "one two");
    alt(&mut view, 'b');
    expect(&mut view, "one ~two");
    restore(&mut view, "one two");
    super::shortcut(&mut view, 'a');
    alt(&mut view, 'd');
    super::shortcut(&mut view, 'e');
    super::shortcut(&mut view, 'y');
    expect(&mut view, " twoone~");
    wrapped(&mut view);
}

fn wrapped(view: &mut super::View) {
    view.display = super::display(24, 20);
    let wide = "\u{754c}".repeat(25);
    restore(view, &wide);
    super::draw(view);
    press(view, event::KeyCode::Up);
    let enter = super::press(event::KeyCode::Enter);
    let mark = super::paste("@");
    super::input(view, mark);
    let (effect, _) = super::input(view, enter);
    let text = submitted(effect).expect("submitted draft");
    let marker = text.chars().position(|ch| ch == '@').expect("marker");
    assert!((10..20).contains(&marker), "{marker}");
}
