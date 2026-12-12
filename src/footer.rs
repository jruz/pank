use pank::{chat, provider::Provider};
use ratatui::{style::Color, text};
use std::{path, time};

pub struct Footer {
    pub metrics: chat::Metrics,
    pub path: String,
    pub plan: (String, String),
    pub refresh: tokio::time::Interval,
}

impl Footer {
    pub fn args(&self, state: &str, provider: &Provider) -> Vec<String> {
        let usage = self.metrics.usage.as_ref();
        let cached = usage.and_then(|data| data.input_tokens_details.as_ref());
        let mut args = vec![
            provider.model.clone(),
            state.to_owned(),
            provider.effort.clone(),
            self.path.clone(),
            usage.map_or_else(String::new, |data| data.input_tokens.to_string()),
            cached
                .and_then(|data| data.cached_tokens)
                .map_or_else(String::new, |count| count.to_string()),
            self.plan.0.clone(),
            self.plan.1.clone(),
        ];
        let now = time::SystemTime::now()
            .duration_since(time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        for window in [&self.metrics.five_hour, &self.metrics.weekly] {
            let Some(data) = window else {
                args.extend([String::new(), String::new()]);
                continue;
            };

            let minutes = data
                .reset_at
                .map(|reset| reset.saturating_sub(now).div_ceil(60));
            args.push(data.used_percent.to_string());
            args.push(minutes.map_or_else(String::new, |value| value.to_string()));
        }
        args.push(provider.label().to_owned());
        args
    }

    pub fn new(cwd: &path::Path) -> Self {
        let directory = cwd.file_name().unwrap_or_default().to_string_lossy();
        let parent = cwd
            .parent()
            .and_then(path::Path::file_name)
            .unwrap_or_default()
            .to_string_lossy();
        Self {
            metrics: chat::Metrics::default(),
            path: format!(".../{parent}/{directory}"),
            plan: (String::new(), String::new()),
            refresh: tokio::time::interval(time::Duration::from_secs(2)),
        }
    }

    pub async fn update(&mut self) {
        let Ok(source) = tokio::fs::read_to_string("PLAN.md").await else {
            self.plan = (String::new(), String::new());
            return;
        };
        let mut done = 0_usize;
        let mut total = 0_usize;
        for line in source.lines().map(str::trim_start) {
            let checked = line.starts_with("- [x]") || line.starts_with("- [X]");
            done += usize::from(checked);
            total += usize::from(checked || line.starts_with("- [ ]"));
        }
        self.plan = (done.to_string(), total.to_string());
    }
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
            line.push_span(text::Span::styled(before, color));
            color = next;
            rest = tail;
        }
        line.push_span(text::Span::styled(rest, color));
        result.push_line(line);
    }
    result
}
