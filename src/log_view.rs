use crate::{command_output, jobs, theme, tool_policy};
use base64::Engine as _;
use crossterm::event::{Event, KeyCode, KeyEventKind};
use pank_gleam::contracts::tools::Event as Policy;
use ratatui::{Frame, style::Stylize as _};
use std::io::{self, Write as _};
use std::path::PathBuf;

pub struct Viewer {
    cursor: Option<usize>,
    editing: bool,
    file: PathBuf,
    heading: String,
    message: String,
    offset: usize,
    path: String,
    query: String,
    registry: jobs::Registry,
    text: String,
}

async fn policy(view: &Viewer, event: Policy) -> Result<String, String> {
    let path = view.file.as_path();
    let file = Some(path);
    tool_policy::request(file, event)
        .await
        .map_err(|error| error.to_string())
}

pub async fn open(registry: jobs::Registry, file: PathBuf, args: &str) -> Result<Viewer, String> {
    let mut view = Viewer {
        registry,
        file,
        offset: 0,
        path: String::new(),
        text: String::new(),
        cursor: None,
        query: String::new(),
        editing: false,
        message: String::new(),
        heading: String::new(),
    };
    let path = args.to_owned();
    let event = Policy::LogReference(path);
    view.path = policy(&view, event).await?;
    update(&mut view).await.map_err(|error| error.to_string())?;
    heading(&mut view).await?;
    Ok(view)
}

async fn heading(view: &mut Viewer) -> Result<(), String> {
    let position = match view.cursor {
        Some(index) => (index + 1).to_string(),
        None => String::new(),
    };
    let event = Policy::LogHeading {
        path: view.path.clone(),
        cursor: position,
        editing: view.editing,
        query: view.query.clone(),
        message: view.message.clone(),
    };
    view.heading = policy(view, event).await?;
    Ok(())
}

async fn update(view: &mut Viewer) -> Result<(), command_output::Error> {
    let log = jobs::log(&view.registry, &view.path).await?;
    let warning = command_output::gap(&log);
    if !warning.is_empty() && view.message != warning {
        warning.clone_into(&mut view.message);
        if let Err(error) = heading(view).await {
            view.heading = error;
        }
    }
    let (text, offset) = command_output::live(log, view.offset).await?;
    view.text.push_str(&text);
    view.offset = offset;
    Ok(())
}

pub async fn refresh(view: &mut Viewer) {
    if let Err(error) = update(view).await {
        view.heading = error.to_string();
    }
}

fn jump(view: &Viewer, pattern: &str, reverse: bool) -> Result<usize, String> {
    let regex = regex::Regex::new(pattern).map_err(|error| error.to_string())?;
    let mut matches = view
        .text
        .lines()
        .enumerate()
        .filter(|(_, line)| regex.is_match(line))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    if reverse {
        matches.reverse();
    }
    matches
        .iter()
        .find(|index| {
            view.cursor.is_none_or(|current| {
                if reverse {
                    **index < current
                } else {
                    **index > current
                }
            })
        })
        .or_else(|| matches.first())
        .copied()
        .ok_or_else(|| "No match".to_owned())
}

async fn apply(view: &mut Viewer, key: &str) -> Result<bool, String> {
    let event = Policy::LogKey {
        key: key.to_owned(),
        editing: view.editing,
    };
    let action = policy(view, event).await?;
    view.message.clear();
    let end = view.text.lines().count().saturating_sub(1);
    let current = match view.cursor {
        Some(index) => index,
        None => end,
    };
    match action.as_str() {
        "close" => return Ok(true),
        "search" => {
            view.editing = true;
            view.query.clear();
        }
        "insert" => view.query.push_str(key),
        "delete" => {
            view.query.pop();
        }
        "cancel" => view.editing = false,
        "find" | "previous" => {
            view.editing = false;
            let index = jump(view, &view.query, action == "previous")?;
            view.cursor = Some(index);
        }
        "error" | "prior-error" => {
            let pattern = policy(view, Policy::LogErrors).await?;
            let index = jump(view, &pattern, action == "prior-error")?;
            view.cursor = Some(index);
        }
        "follow" => view.cursor = None,
        "up" | "down" => {
            let index = if action == "up" {
                current.saturating_sub(1)
            } else {
                end.min(current + 1)
            };
            view.cursor = Some(index);
        }
        "copy" => {
            clipboard(&view.text).map_err(|error| error.to_string())?;
            view.message.push_str("Copied");
        }
        "stop" => {
            let (id, _) =
                command_output::reference(&view.path).map_err(|error| error.to_string())?;
            let raw = id.to_string();
            let path = view.file.as_path();
            let file = Some(path);
            view.message = jobs::dispatch(&view.registry, file, "stop-job", &raw).await;
        }
        "ignore" => {}
        _ => return Err(format!("Unknown log action: {action}")),
    }
    Ok(false)
}

pub async fn handle(view: &mut Viewer, event: Event) -> bool {
    let Event::Key(key) = event else {
        return false;
    };
    if key.kind == KeyEventKind::Release {
        return false;
    }
    let name = if let KeyCode::Char(ch) = key.code {
        ch.to_string()
    } else {
        format!("{:?}", key.code)
    };
    match apply(view, &name).await {
        Ok(true) => return true,
        Ok(false) => {}
        Err(error) => view.message = error,
    }
    if let Err(error) = heading(view).await {
        view.heading = error;
    }
    false
}

pub fn render(frame: &mut Frame<'_>, view: &Viewer, colors: &theme::Palette) {
    paint(frame, &view.heading, &view.text, view.cursor, colors);
}
pub fn paint(
    frame: &mut Frame<'_>,
    heading: &str,
    text: &str,
    cursor: Option<usize>,
    colors: &theme::Palette,
) {
    let area = frame.area();
    let available = area.height.saturating_sub(1);
    let height = usize::from(available);
    let middle = height.midpoint(0);
    let first = match cursor {
        None => text.lines().count().saturating_sub(height),
        Some(index) => index.saturating_sub(middle),
    };
    let mut rows = vec![ratatui::text::Line::from(heading).fg(colors.accent).bold()];
    for (index, line) in text.lines().enumerate().skip(first).take(height) {
        let safe = line
            .chars()
            .filter(|ch| !ch.is_control())
            .collect::<String>();
        let numbered = format!("{:>6}  {safe}", index + 1);
        let row = ratatui::text::Line::from(numbered);
        rows.push(if cursor == Some(index) {
            row.reversed()
        } else {
            row
        });
    }
    crate::capabilities::render::rows(frame, rows);
}

pub fn clipboard(text: &str) -> io::Result<()> {
    let encoded = base64::engine::general_purpose::STANDARD.encode(text);
    let mut stdout = io::stdout();
    write!(stdout, "\x1b]52;c;{encoded}\x07")?;
    stdout.flush()
}
