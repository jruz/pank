use pank_gleam::contracts::{
    cache,
    chat::{Node, RenderedItem},
    listener::{self, Presentation},
    scenario::{self, Preview},
    sources::Fact,
};
use serde::Serialize;
use std::{collections::BTreeMap, fs, io};

#[derive(Serialize)]
struct Span {
    fit: bool,
    bold: bool,
    style: String,
    text: String,
}
type Line = Vec<Span>;
type Rows = Vec<Line>;

fn span(style: &str, text: &str) -> Span {
    Span {
        fit: false,
        bold: false,
        style: style.into(),
        text: text.into(),
    }
}
fn line(style: &str, text: &str) -> Line {
    vec![span(style, text)]
}

fn node(doc: &Node, style: &str) -> Rows {
    match doc {
        Node::Empty => vec![],
        Node::Text(text) => vec![line(style, text)],
        Node::Target { name, child } => node(child, name),
        Node::Style { role, child } if role == "bold" => {
            let mut rows = node(child, style);
            for span in rows.iter_mut().flatten() {
                span.bold = true;
            }
            rows
        }
        Node::Style { role, child } => node(child, role),
        Node::Highlight { code, .. } => vec![line(style, code)],
        Node::Fit { child, .. } => {
            let mut rows = node(child, style);
            for span in rows.iter_mut().flatten() {
                span.fit = true;
            }
            rows
        }
        Node::Fill(child) | Node::Hyperlink { child, .. } => node(child, style),
        Node::Row(items) => vec![
            items
                .iter()
                .flat_map(|item| node(item, style))
                .flatten()
                .collect(),
        ],
        Node::Column(items) => items.iter().flat_map(|item| node(item, style)).collect(),
        Node::Grid { rows, bar, .. } => rows
            .iter()
            .map(|cells| {
                cells
                    .iter()
                    .flat_map(|cell| {
                        let mut parts = line(style, bar);
                        let content = node(cell, style).into_iter().flatten();
                        parts.extend(content);
                        parts
                    })
                    .collect()
            })
            .collect(),
    }
}

fn status(text: &str) -> Line {
    text.split("[[")
        .filter(|part| !part.is_empty())
        .map(|part| match part.split_once("]]") {
            Some((style, body)) => span(style, body),
            None => span("", part),
        })
        .collect()
}

fn hints(items: &[(String, String)]) -> String {
    items
        .iter()
        .map(|(key, label)| format!("{key} {label}"))
        .collect::<Vec<_>>()
        .join("    ")
}

fn rows(view: &Preview) -> Rows {
    match view {
        Preview::Activity(activity) => activity.rows.iter().flat_map(|row| node(row, "")).collect(),
        Preview::Cache(cache::NextContext::Reference(row) | cache::NextContext::Compact(row)) => {
            vec![line(&row.target, &row.text)]
        }
        Preview::Cache(cache::NextContext::Continue) => vec![],
        Preview::Conversation(_, chat) => chat
            .items
            .iter()
            .flat_map(|item| match item {
                RenderedItem::User { content, .. } => node(content, "chat.user.text"),
                RenderedItem::Assistant {
                    content, footer, ..
                } => {
                    let mut lines = node(content, "chat.agent.text");
                    let footer = node(footer, "chat.quote");
                    lines.extend(footer);
                    lines
                }
            })
            .collect(),
        Preview::Context(panel) => {
            let mut lines = vec![line("accent", &panel.modal.title)];
            let rows = panel
                .rows
                .iter()
                .map(|row| row.iter().map(|s| span(&s.style, &s.text)).collect());
            lines.extend(rows);
            let controls = hints(&panel.modal.controls);
            let row = line("muted", &controls);
            lines.push(row);
            lines
        }
        Preview::Help(help) => {
            let mut lines = vec![line("accent", &help.modal.title)];
            let width = help.key_column.get();
            let width = usize::from(width);
            for section in &help.sections {
                let title = line("bold", &section.title);
                lines.push(title);
                let shortcuts = section.shortcuts.iter().map(|s| {
                    let key = format!("{:<width$}", s.key);
                    vec![span("accent", &key), span("", &s.description)]
                });
                lines.extend(shortcuts);
            }
            let controls = hints(&help.modal.controls);
            let row = line("muted", &controls);
            lines.push(row);
            lines
        }
        Preview::Input(draft, input) => {
            let mut lines = Vec::new();
            if !input.dialog.cards.is_empty() {
                let row = line("accent", &input.dialog.modal.title);
                lines.push(row);
            }
            let rows = input
                .dialog
                .cards
                .iter()
                .flatten()
                .chain(&input.menu)
                .map(|row| row.iter().map(|s| span(&s.style, &s.text)).collect());
            lines.extend(rows);
            if !input.dialog.cards.is_empty() {
                let controls = hints(&input.dialog.modal.controls);
                let row = line("muted", &controls);
                lines.push(row);
            }
            if !draft.is_empty() {
                lines.push(vec![
                    span("input.border", &input.prefix),
                    span("input.text", &draft.join("\n")),
                ]);
            }
            lines
        }
        Preview::Interface(interface) => vec![line("", &interface.prompt)],
        Preview::Layout(size, layout) => {
            let mut lines = vec![line("accent", &format!("{} × {}", size.width, size.height))];
            let rows = layout
                .blocks
                .iter()
                .filter(|b| b.visible)
                .map(|b| line("", &b.name));
            lines.extend(rows);
            lines
        }
        Preview::Log { heading, text } => vec![
            line("accent", &heading.title),
            line("", text),
            line("muted", &hints(&heading.controls)),
        ],
        Preview::Messages(messages) => messages.iter().map(|m| line(&m.target, &m.text)).collect(),
        Preview::Notice(text) => vec![line("", text)],
        Preview::Panel(panel) => panel
            .iter()
            .map(|row| {
                row.iter()
                    .map(|s| match &s.target {
                        Some(target) => span(target, &s.text),
                        None => span("", &s.text),
                    })
                    .collect()
            })
            .collect(),
        Preview::Status(rows) => rows
            .iter()
            .map(|row| row.iter().flat_map(|cell| status(&cell.text)).collect())
            .collect(),
        Preview::Theme(theme) => theme
            .colors
            .iter()
            .map(|(name, color)| line(name, &format!("■ {name}  {color}")))
            .collect(),
        Preview::Tools(tools) => {
            let mut lines = vec![line("keyword", &tools.panel.modal.title)];
            let cards = tools.cards.iter().flat_map(|card| node(card, ""));
            lines.extend(cards);
            let controls = hints(&tools.panel.modal.controls);
            let row = line("muted", &controls);
            lines.push(row);
            lines
        }
    }
}

fn listener_rows(preview: listener::Preview) -> Rows {
    let mut lines = Vec::new();
    for row in preview.rows {
        match row {
            Presentation::Notice(text) => {
                let row = line("muted", &text);
                lines.push(row);
            }
            Presentation::Message(text) => {
                let row = line("chat.agent.text", &text);
                lines.push(row);
            }
            Presentation::Cards(cards) => {
                for card in cards {
                    let rows = node(&card, "");
                    lines.extend(rows);
                }
            }
        }
    }
    if lines.is_empty() {
        for (name, fact) in preview.facts {
            let value = match fact {
                Fact::Text { value } => value,
                Fact::Missing => "Missing".into(),
                Fact::Invalid => "Invalid".into(),
                Fact::Ready { completed, total } => format!("{completed}/{total}"),
            };
            lines.push(vec![span("accent", &format!("{name}  ")), span("", &value)]);
        }
    }
    lines
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let views = scenario::bundled()?;
    let theme = views
        .values()
        .find_map(|view| match view {
            Preview::Theme(theme) => Some(theme),
            _ => None,
        })
        .ok_or("Missing theme scenario")?;
    let mut scenarios: BTreeMap<_, _> = views
        .iter()
        .map(|(name, view)| (name.clone(), rows(view)))
        .collect();
    let listeners = fs::read_dir("extensions/src/listeners")?;
    for entry in listeners {
        let path = entry?.path();
        if path.extension().is_none_or(|ext| ext != "gleam") {
            continue;
        }
        let owner = path
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("Invalid listener filename")?;
        let source = fs::read_to_string(&path)?;
        let previews =
            scenario::listener_previews(&source).map_err(|error| format!("{owner}: {error}"))?;
        for (name, preview) in previews {
            let key = format!("{owner}.{name}");
            if scenarios.contains_key(&key) {
                let error = format!("Duplicate scenario: {key}");
                let duplicate = error.into();
                return Err(duplicate);
            }
            let rows = listener_rows(preview);
            scenarios.insert(key, rows);
        }
    }
    let stdout = io::stdout();
    serde_json::to_writer(
        stdout,
        &serde_json::json!({"theme":theme,"scenarios":scenarios}),
    )?;
    Ok(())
}
