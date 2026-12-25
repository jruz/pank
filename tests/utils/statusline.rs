use pank::{chat, terminal, ui};
use tokio::fs;

fn metrics(input: u32, cached: u32, short: Option<f64>, long: Option<f64>) -> chat::Metrics {
    let window = |used_percent| chat::Window {
        minutes: 300,
        reset_at: None,
        used_percent,
    };
    chat::Metrics {
        usage: Some(chat::Usage {
            input_tokens: input,
            input_tokens_details: Some(chat::Details {
                cache_write_tokens: None,
                cached_tokens: Some(cached),
            }),
        }),
        five_hour: short.map(window),
        missed: cached == 0,
        weekly: long.map(window),
        ..chat::Metrics::default()
    }
}

fn report(view: &mut super::View, metrics: chat::Metrics) -> String {
    terminal::update(&mut view.screen, ui::Message::Reset);
    let provider = pank::provider::preset("codex/gpt-6.3-astra:medium").expect("provider");
    let owner = ui::Message::Begin(&provider);
    terminal::update(&mut view.screen, owner);
    let progress = pank::session::Event::Progress(metrics);
    let event = ui::Message::Agent(progress);
    terminal::update(&mut view.screen, event);
    super::draw(view)
}

fn color(view: &super::View, text: &str, expected: ratatui::style::Color) {
    let buffer = view.display.backend().buffer();
    let width = usize::from(buffer.area.width);
    let cells = buffer
        .content()
        .chunks(width)
        .find_map(|row| {
            let line = row
                .iter()
                .map(ratatui::buffer::Cell::symbol)
                .collect::<String>();
            let position = line.find(text)?;
            let column = line.get(..position)?.chars().count();
            row.get(column..column + text.chars().count())
        })
        .expect("visible styled text");
    assert!(cells.iter().all(|cell| cell.fg == expected), "{cells:?}");
}

pub async fn layouts() {
    let short_used: f64 = 59.0;
    let warning_used: f64 = 60.0;
    let long_used: f64 = 90.0;
    let root = std::env::temp_dir().join(format!("pank-statusline-{}", std::process::id()));
    fs::create_dir(&root).await.expect("extension directory");
    let screen = terminal::new_screen(&root, None).await.expect("screen");
    let display = super::display(200, 36);
    let mut view = super::View { display, screen };
    let empty = super::draw(&mut view);
    assert!(empty.contains("codex/gpt-6.3-astra:medium"));
    assert!(!empty.contains("Context:") && !empty.contains("5h:") && !empty.contains("7d:"));
    let short = Some(short_used);
    let warning = Some(warning_used);
    let long = Some(long_used);
    let initial_metrics = metrics(320_000, 160_000, short, long);
    let bundled = report(&mut view, initial_metrics);
    let footer = bundled
        .lines()
        .find(|line| line.contains("codex/"))
        .expect("footer");
    assert!(
        footer.contains("Context: \u{2501}\u{2501}\u{2501}\u{2501}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500} 37%  5h: \u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500} 41%  7d: \u{2501}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500} 10%"),
        "{bundled}"
    );
    color(
        &view,
        "\u{2501}\u{2501}\u{2501}",
        ratatui::style::Color::Cyan,
    );
    let weekly_metrics = metrics(640_000, 160_000, None, warning);
    let weekly = report(&mut view, weekly_metrics);
    assert!(weekly.contains("5h:"));
    assert!(weekly.contains(
        "7d: \u{2501}\u{2501}\u{2501}\u{2501}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500} 40%"
    ));
    color(
        &view,
        "\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}",
        ratatui::style::Color::Yellow,
    );
    let file = root.join("statusline.scm");
    fs::write(&file, include_str!("../../examples/plan/statusline.scm"))
        .await
        .expect("personal statusline");
    super::interface::reload(&mut view, "Cache:").await;
    let personal_metrics = metrics(320_000, 160_000, short, long);
    let personal = report(&mut view, personal_metrics);
    for value in [
        "Context: \u{2501}\u{2501}\u{2501}\u{2501}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500} 37% (320k)",
        "Cache:   \u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500} 50% (160k)",
        "5h: \u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500} 41%",
        "7d: \u{2501}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500} 10%",
        "Model: gpt-6.3-astra",
    ] {
        assert!(personal.contains(value), "{personal}");
    }
    color(
        &view,
        "\u{2501}\u{2501}\u{2501}",
        ratatui::style::Color::Cyan,
    );
    let miss_metrics = metrics(640_000, 0, warning, long);
    let miss = report(&mut view, miss_metrics);
    assert!(miss.contains("MISS"));
    color(&view, "MISS", ratatui::style::Color::Red);
    color(
        &view,
        "\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}",
        ratatui::style::Color::Yellow,
    );
    fs::remove_file(file).await.expect("remove replacement");
    let restored = super::interface::reload(&mut view, "codex/gpt-6.3-astra:medium").await;
    assert!(restored.contains("Cache: MISS") && !restored.contains("PLAN.md:"));
    color(&view, "MISS", ratatui::style::Color::Red);
    fs::remove_dir_all(root).await.expect("cleanup");
}

pub async fn standalone() {
    let root = std::env::temp_dir().join(format!("pank-standalone-{}", std::process::id()));
    fs::create_dir(&root).await.expect("extension directory");
    let file = root.join("statusline.scm");
    let source = r#"(define (render-statusline)
        (set-extension-state! "remembered")
        (string-append "Standalone: " (ui-field (ui-field (ui-snapshot) "model") "name")))"#;
    fs::write(&file, source).await.expect("standalone");
    let screen = terminal::new_screen(&root, None).await.expect("screen");
    let display = super::display(200, 36);
    let mut view = super::View { display, screen };
    assert!(super::draw(&mut view).contains("Standalone: gpt-6.3-astra"));
    fs::write(
        &file,
        r#"(define (render-statusline) (string-append "Reloaded: " (extension-state)))"#,
    )
    .await
    .expect("replacement");
    super::interface::reload(&mut view, "Reloaded: remembered").await;
    fs::remove_file(file).await.expect("remove replacement");
    super::interface::reload(&mut view, "codex/gpt-6.3-astra:medium").await;
    fs::remove_dir_all(root).await.expect("cleanup");
}
