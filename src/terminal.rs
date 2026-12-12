use crossterm::event;
use futures_util::StreamExt as _;
use pank::{chat, config, sessions};
use ratatui::{layout, style::Stylize as _, widgets};
use std::io;
use tokio::sync::mpsc;

enum Action {
    Cancel,
    Refresh,
    Submit,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Config(#[from] std::env::VarError),
    #[error("Terminal disconnected")]
    Disconnected,
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Sessions(#[from] sessions::Error),
    #[error(transparent)]
    Size(#[from] std::num::TryFromIntError),
    #[error(transparent)]
    Time(#[from] std::time::SystemTimeError),
}

struct Screen {
    draft: String,
    status: &'static str,
    transcript: String,
}

fn draw(terminal: &mut ratatui::DefaultTerminal, screen: &Screen) -> Result<(), Error> {
    let area = terminal.size()?;
    let prompt = widgets::Paragraph::new(format!("› {}▏", screen.draft))
        .wrap(widgets::Wrap { trim: false })
        .cyan();
    let lines = prompt.line_count(area.width);
    let total = u16::try_from(lines)?;
    let limit = area.height.midpoint(0);
    let height = total.min(limit);
    let prompt = prompt.scroll((total - height, 0));
    let transcript = screen.transcript.as_str();
    let chat = widgets::Paragraph::new(transcript).wrap(widgets::Wrap { trim: false });
    let count = chat.line_count(area.width);
    let rows = u16::try_from(count)?;
    terminal.draw(|frame| {
        let constraints = [
            layout::Constraint::Fill(1),
            layout::Constraint::Length(height),
            layout::Constraint::Length(1),
        ];
        let rect = frame.area();
        let [body, editor, bar] = layout::Layout::vertical(constraints).areas(rect);
        let offset = rows.saturating_sub(body.height);
        let visible = chat.scroll((offset, 0));
        frame.render_widget(visible, body);
        frame.render_widget(prompt, editor);
        let status =
            widgets::Paragraph::new(format!("Pank · {} · {}", pank::provider::Provider::default().model, screen.status)).yellow();
        frame.render_widget(status, bar);
    })?;
    Ok(())
}

async fn input(events: &mut event::EventStream, draft: &mut String) -> Result<Action, Error> {
    let Some(event) = events.next().await else {
        return Err(Error::Disconnected);
    };
    if let event::Event::Key(key) = event?
        && key.kind != event::KeyEventKind::Release
    {
        if key.code == event::KeyCode::Char('c')
            && key.modifiers.contains(event::KeyModifiers::CONTROL)
        {
            return Ok(Action::Cancel);
        }
        if key.code == event::KeyCode::Enter && !draft.trim().is_empty() {
            return Ok(Action::Submit);
        }
        if let event::KeyCode::Char(ch) = key.code {
            draft.push(ch);
        }
        if key.code == event::KeyCode::Backspace {
            draft.pop();
        }
    }
    Ok(Action::Refresh)
}

async fn reply(
    terminal: &mut ratatui::DefaultTerminal,
    screen: &mut Screen,
    events: &mut event::EventStream,
    request: &mut pank::context::Conversation,
    client: &reqwest::Client,
    port: Option<u16>,
) -> Result<bool, Error> {
    let (sender, mut receiver) = mpsc::channel(32);
    let provider = pank::provider::Provider::default();
    let mut pending = std::pin::pin!(chat::send(client, port, &provider, request, &sender));

    screen.status = "Streaming | Ctrl-C cancel";
    loop {
        draw(terminal, screen)?;
        tokio::select! {
            action=input(events,&mut screen.draft) => if matches!(action?,Action::Cancel) {
                screen.transcript.push_str(" [cancelled]");
                return Ok(false);
            },
            Some(delta)=receiver.recv()=>screen.transcript.push_str(&delta),
            result=&mut pending=>{
                receiver.close();
                while let Some(delta)=receiver.recv().await {
                    screen.transcript.push_str(&delta);
                }
                if let Err(error)=result {
                    let notice=format!(" [error: {error}]"); screen.transcript.push_str(&notice);
                    return Ok(false);
                }
                return Ok(true);
            }
        }
    }
}

fn session_id() -> Result<String, Error> {
    let now = std::time::SystemTime::now();
    let elapsed = now.duration_since(std::time::UNIX_EPOCH)?;
    let id = elapsed.as_nanos().to_string();
    Ok(id)
}

fn transcript(items: &[serde_json::Value]) -> String {
    let mut text = String::new();
    for item in items {
        let Some(role) = item.get("role").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let Some(content) = item.get("content") else {
            continue;
        };
        text.push_str(role);
        text.push_str(": ");
        if let Some(message) = content.as_str() {
            text.push_str(message);
        }
        if let Some(parts) = content.as_array() {
            for part in parts {
                if let Some(value) = part.get("text").and_then(serde_json::Value::as_str) {
                    text.push_str(value);
                }
            }
        }
        text.push_str("\n\n");
    }
    text
}

async fn session(terminal: &mut ratatui::DefaultTerminal, port: Option<u16>) -> Result<(), Error> {
    let policy = reqwest::redirect::Policy::none();
    let client = reqwest::Client::builder().redirect(policy).build()?;
    let mut history = pank::context::Conversation::default();
    let root = config::credentials()?.with_file_name("sessions");
    let project = match port {
        None => config::project()?,
        Some(value) => format!("fixture-{value}"),
    };
    let mut id = session_id()?;
    let mut events = event::EventStream::new();
    let mut screen = Screen {
        transcript: String::new(),
        draft: String::new(),
        status: "Enter send | Ctrl-C exit",
    };
    loop {
        screen.status = "Enter send | /resume | /new | Ctrl-C exit";
        draw(terminal, &screen)?;
        match input(&mut events, &mut screen.draft).await? {
            Action::Cancel => break,
            Action::Refresh => continue,
            Action::Submit => {}
        }
        let draft = std::mem::take(&mut screen.draft);
        match draft.trim() {
            "/new" => {
                history = pank::context::Conversation::default();
                screen.transcript.clear();
                id = session_id()?;
                continue;
            }
            "/resume" => {
                match sessions::resume(&root, &project).await {
                    Ok(saved) => {
                        history = saved;
                        screen.transcript = transcript(&history.history);
                        screen.transcript.push_str("Resumed conversation.\n\n");
                        id = session_id()?;
                    }
                    Err(error) => {
                        let notice = format!("Cannot resume: {error}\n");
                        screen.transcript.push_str(&notice);
                    }
                }
                continue;
            }
            _ => {}
        }
        let heading = format!("You: {draft}\n\nPank: ");
        screen.transcript.push_str(&heading);
        let start = history.history.len();
        let previous = history.omitted.clone();
        history.cache_key.get_or_insert_with(|| format!("pank-{id}"));
        let user = serde_json::json!({"role":"user","content":draft});
        history.history.push(user);
        if reply(
            terminal,
            &mut screen,
            &mut events,
            &mut history,
            &client,
            port,
        )
        .await?
        {
            if let Err(error) = sessions::save(&root, &project, &id, &history).await {
                let notice = format!("\nCannot save conversation: {error}");
                screen.transcript.push_str(&notice);
            }
        } else {
            history.history.truncate(start);
            history.omitted = previous;
        }
        screen.transcript.push_str("\n\n");
    }
    Ok(())
}

#[tracing::instrument]
pub async fn run(port: Option<u16>) -> Result<(), Error> {
    let mut terminal = ratatui::try_init()?;
    let result = session(&mut terminal, port).await;
    ratatui::try_restore()?;
    result
}
