use pank::{
    chat,
    provider::{self, Provider},
};
use ratatui::{style::Color, text};
use std::{path, time};

pub struct Footer {
    pub metrics: chat::Metrics,
    pub path: String,
    pub plan: (String, String),
    pub refresh: tokio::time::Interval,
}

fn display<T>(number: Option<T>) -> String
where
    T: ToString,
{
    match number {
        Some(value) => value.to_string(),
        None => String::new(),
    }
}

pub fn args(footer: &Footer, state: &str, provider: &Provider) -> Vec<String> {
    let usage = footer.metrics.usage.as_ref();
    let input = usage.map(|data| data.input_tokens);
    let cached = usage
        .and_then(|data| data.input_tokens_details.as_ref())
        .and_then(|data| data.cached_tokens);
    let mut args = vec![
        provider.model.clone(),
        state.to_owned(),
        provider.effort.clone(),
        footer.path.clone(),
        display(input),
        display(cached),
        footer.plan.0.clone(),
        footer.plan.1.clone(),
    ];
    let now = time::SystemTime::now().duration_since(time::UNIX_EPOCH);
    for window in [&footer.metrics.five_hour, &footer.metrics.weekly] {
        let Some(data) = window else {
            args.extend([String::new(), String::new()]);
            continue;
        };
        let minutes = match &now {
            Ok(duration) => {
                let epoch = duration.as_secs();
                let remaining = data
                    .reset_at
                    .map(|reset| reset.saturating_sub(epoch).div_ceil(60));
                display(remaining)
            }
            Err(error) => format!("Clock error: {error}"),
        };
        let percent = data.used_percent.to_string();
        args.extend([percent, minutes]);
    }
    let label = provider::label(provider).to_owned();
    args.push(label);
    args
}

pub fn new(cwd: &path::Path) -> Footer {
    let path = match (
        cwd.parent().and_then(path::Path::file_name),
        cwd.file_name(),
    ) {
        (Some(parent), Some(name)) => format!(".../{}/{}", parent.display(), name.display()),
        _ => cwd.display().to_string(),
    };
    let interval = time::Duration::from_secs(2);
    Footer {
        metrics: chat::Metrics::default(),
        path,
        plan: (String::new(), String::new()),
        refresh: tokio::time::interval(interval),
    }
}

pub async fn update(footer: &mut Footer) {
    let Ok(source) = tokio::fs::read_to_string("PLAN.md").await else {
        footer.plan = (String::new(), String::new());
        return;
    };
    let mut done = 0_usize;
    let mut total = 0_usize;
    for line in source.lines().map(str::trim_start) {
        let checked = line.starts_with("- [x]") || line.starts_with("- [X]");
        done += usize::from(checked);
        total += usize::from(checked || line.starts_with("- [ ]"));
    }
    footer.plan = (done.to_string(), total.to_string());
}

pub fn styled(source: &str) -> text::Text<'_> {
    let mut result = text::Text::default();
    for row in source.lines() {
        let mut line = text::Line::default();
        let mut rest = row;
        let mut color = Color::Reset;
        while let Some((before, after)) = rest.split_once("[[") {
            let Some((tag, tail)) = after.split_once("]]") else {
                break;
            };
            let next = match tag {
                "dim" => Color::DarkGray,
                "accent" => Color::Cyan,
                "success" => Color::Green,
                "warning" => Color::Yellow,
                "error" => Color::Red,
                "text" => Color::Reset,
                _ => break,
            };
            let span = text::Span::styled(before, color);
            line.push_span(span);
            color = next;
            rest = tail;
        }
        let span = text::Span::styled(rest, color);
        line.push_span(span);
        result.push_line(line);
    }
    result
}
