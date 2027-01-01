use crate::capabilities::{popup, render};
use crate::{command_output, completion::bindings, jobs, theme, tool_policy};
use base64::Engine as _;
use crossterm::event::{Event, KeyCode, KeyEventKind};
use pank_gleam::contracts::Modal;
use pank_gleam::contracts::editor::{Binding, Bindings};
use pank_gleam::contracts::tools::Event as Policy;
use ratatui::Frame;
use std::io::{self, Write as _};
use std::path::PathBuf;

pub struct Viewer {
    cursor: Option<usize>,
    editing: bool,
    file: PathBuf,
    heading: Modal,
    message: String,
    offset: usize,
    path: String,
    popup: popup::State,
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
        popup: popup::State::default(),
        registry,
        file,
        offset: 0,
        path: String::new(),
        text: String::new(),
        cursor: None,
        query: String::new(),
        editing: false,
        message: String::new(),
        heading: Modal::default(),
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
    let file = view.file.as_path();
    let source = Some(file);
    view.heading = tool_policy::request(source, event)
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}

async fn update(view: &mut Viewer) -> Result<(), command_output::Error> {
    let log = jobs::log(&view.registry, &view.path).await?;
    let warning = command_output::gap(&log);
    if !warning.is_empty() && view.message != warning {
        warning.clone_into(&mut view.message);
        if let Err(error) = heading(view).await {
            view.heading.title = error;
        }
    }
    let (text, offset) = command_output::live(log, view.offset).await?;
    view.text.push_str(&text);
    view.offset = offset;
    Ok(())
}

pub async fn refresh(view: &mut Viewer) {
    if let Err(error) = update(view).await {
        view.heading.title = error.to_string();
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

pub fn position(view: &Viewer) -> (popup::State, Option<usize>) {
    (view.popup, view.cursor)
}

async fn apply(view: &mut Viewer, key: &str) -> Result<bool, String> {
    let event = Policy::LogKey {
        key: key.to_owned(),
        editing: view.editing,
    };
    let action = policy(view, event).await?;
    view.message.clear();
    let end = view.text.lines().count().saturating_sub(1);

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
        "follow" => view.cursor = view.cursor.is_none().then_some(end),
        "copy" => {
            clipboard(&view.text).map_err(|error| error.to_string())?;
            view.message.push_str("Copied");
        }
        "ignore" => {}
        _ => return Err(format!("Unknown log action: {action}")),
    }
    Ok(false)
}

pub fn navigate(view: &mut Viewer, binding: Binding) -> bool {
    let count = view.text.lines().count();
    let mut index = match view.cursor {
        Some(selected) => selected,
        None => count.saturating_sub(1),
    };
    if !popup::navigate(&mut view.popup, &mut index, count, binding) {
        return false;
    }
    if !matches!(binding, Binding::ToggleScreen) {
        view.cursor = Some(index);
    }
    view.message.clear();
    true
}

pub async fn handle(view: &mut Viewer, event: Event, keys: &Bindings) -> bool {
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
    if view.editing
        || !bindings::navigation(key, &name, keys).is_some_and(|binding| navigate(view, binding))
    {
        match apply(view, &name).await {
            Ok(true) => return true,
            Ok(false) => {}
            Err(error) => view.message = error,
        }
    }
    if let Err(error) = heading(view).await {
        view.heading.title = error;
    }
    false
}

pub fn render(
    frame: &mut Frame<'_>,
    view: &Viewer,
    colors: &theme::Palette,
) -> ratatui::layout::Rect {
    paint(
        frame,
        &view.heading,
        &view.text,
        view.cursor,
        colors,
        view.popup,
    )
}
pub fn paint(
    frame: &mut Frame<'_>,
    heading: &Modal,
    text: &str,
    cursor: Option<usize>,
    colors: &theme::Palette,
    state: popup::State,
) -> ratatui::layout::Rect {
    let limit = popup::size(state, popup::Size::Wide);
    let width = popup::width(frame.area().width, limit);
    let footer = popup::shortcuts(&heading.controls, colors, width);
    let dialog = popup::Dialog {
        tabs: popup::tabs(heading, colors),
        title: popup::heading(&heading.title, colors),
        limit,
        footer,
    };
    let count = text.lines().count();
    let lines = text.lines().enumerate().map(|(index, line)| {
        let safe = line
            .chars()
            .filter(|ch| !ch.is_control())
            .collect::<String>();
        let numbered = format!("{:>6}  {safe}", index + 1);
        ratatui::text::Line::from(numbered)
    });
    render::list(frame, dialog, colors, count, cursor, lines)
}

pub fn clipboard(text: &str) -> io::Result<()> {
    let encoded = base64::engine::general_purpose::STANDARD.encode(text);
    let mut stdout = io::stdout();
    write!(stdout, "\x1b]52;c;{encoded}\x07")?;
    stdout.flush()
}
