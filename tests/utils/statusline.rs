use pank::{chat, terminal, ui};
use tokio::fs;

fn metrics(input: u32, cached: u32, short: Option<f64>, long: Option<f64>) -> chat::Metrics {
    let window = |used_percent| chat::Window {
        minutes: 300,
        reset_at: None,
        used_percent,
    };
    let reported = serde_json::json!({"input_tokens": input, "input_tokens_details": {"cached_tokens": cached}});
    let counts = reported.clone();
    let usage = serde_json::from_value(counts).expect("reported usage");
    let record = pank::requests::Record {
        changed: None,
        fingerprint: None,
        provider: "codex".to_owned(),
        model: "gpt-6.3-astra".to_owned(),
        received: None,
        sent: None,
        thinking_level: "medium".to_owned(),
        usage: Some(reported),
    };
    chat::Metrics {
        cache: vec![record],
        usage: Some(usage),
        five_hour: short.map(window),
        missed: cached == 0,
        weekly: long.map(window),
        ..chat::Metrics::default()
    }
}

async fn report(view: &mut super::View, metrics: chat::Metrics, expected: &str) -> String {
    let provider = pank::provider::preset("codex/gpt-6.3-astra:medium").expect("provider");
    let owner = ui::Message::Begin(&provider);
    terminal::update(&mut view.screen, owner);
    let progress = pank::session::Event::Progress(metrics);
    let event = ui::Message::Agent(progress);
    terminal::update(&mut view.screen, event);
    super::draw(view);
    super::interface::reload(view, expected).await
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
    let executable = env!("CARGO_BIN_EXE_pank").as_ref();
    let screen = terminal::new_screen(executable, &root, None)
        .await
        .expect("screen");
    let display = super::display(200, 36);
    let mut view = super::View { display, screen };
    super::draw(&mut view);
    let empty = super::interface::reload(&mut view, "codex/gpt-6.3-astra:medium").await;
    assert!(empty.contains("codex/gpt-6.3-astra:medium"));
    assert!(!empty.contains("Context:") && !empty.contains("5h:") && !empty.contains("7d:"));
    let short = Some(short_used);
    let warning = Some(warning_used);
    let long = Some(long_used);
    let initial_metrics = metrics(100_000, 50_000, short, long);
    let bundled = report(&mut view, initial_metrics, "37%").await;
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
    let weekly_metrics = metrics(200_000, 50_000, None, warning);
    let weekly = report(&mut view, weekly_metrics, "40%").await;
    assert!(weekly.contains("5h:"));
    assert!(weekly.contains(
        "7d: \u{2501}\u{2501}\u{2501}\u{2501}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500} 40%"
    ));
    color(
        &view,
        "\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}",
        ratatui::style::Color::Yellow,
    );
    let file = root.join("statusline.gleam");
    fs::write(&file, include_str!("../../examples/plan/statusline.gleam"))
        .await
        .expect("personal statusline");
    super::interface::reload(&mut view, "Cache:").await;
    let accent = ratatui::style::Color::Rgb(138, 190, 183);
    let error = ratatui::style::Color::Rgb(204, 102, 102);
    let warning_color = ratatui::style::Color::Rgb(255, 153, 0);
    let personal_metrics = metrics(100_000, 50_000, short, long);
    let personal = report(&mut view, personal_metrics, "100k").await;
    for value in [
        "Context: \u{2501}\u{2501}\u{2501}\u{2501}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500} 37% (100k)",
        "Cache:   \u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500} 50% (50k)",
        "5h: \u{2501}\u{2501}\u{2501}\u{2501}\u{2501}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500} 41%",
        "7d: \u{2501}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500} 10%",
        "Model: gpt-6.3-astra",
    ] {
        assert!(personal.contains(value), "{personal}");
    }
    color(&view, "\u{2501}\u{2501}\u{2501}", accent);
    let miss_metrics = metrics(200_000, 0, warning, long);
    let miss = report(&mut view, miss_metrics, "MISS").await;
    assert!(miss.contains("MISS"));
    color(&view, "MISS", error);
    color(
        &view,
        "\u{2501}\u{2501}\u{2501}\u{2501}\u{2501}",
        warning_color,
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
    let file = root.join("statusline.gleam");
    let source = r#"import pank/status
import pank/facts
pub fn render(data:status.Status)->status.Rows {
 [[status.Remaining("Standalone: " <> facts.model_name(data.facts.model), "")]]
}"#;
    fs::write(&file, source).await.expect("standalone");
    let executable = env!("CARGO_BIN_EXE_pank").as_ref();
    let screen = terminal::new_screen(executable, &root, None)
        .await
        .expect("screen");
    let display = super::display(200, 36);
    let mut view = super::View { display, screen };
    super::draw(&mut view);
    super::interface::reload(&mut view, "Standalone: gpt-6.3-astra").await;
    let replacement = source.replace("Standalone:", "Reloaded:");
    fs::write(&file, replacement).await.expect("replacement");
    super::interface::reload(&mut view, "Reloaded: gpt-6.3-astra").await;
    fs::remove_file(file).await.expect("remove replacement");
    super::interface::reload(&mut view, "codex/gpt-6.3-astra:medium").await;
    fs::remove_dir_all(root).await.expect("cleanup");
}
