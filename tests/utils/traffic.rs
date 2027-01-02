use crossterm::event;
use pank::{chat, orchestration, roles, session, terminal};
use std::{path, sync::atomic, time};
use tokio::sync::mpsc;

const INPUT_INTERVAL: usize = 180;
const STREAM_LIMIT: time::Duration = time::Duration::from_secs(60);

async fn traffic(
    channels: session::Channels,
    count: &atomic::AtomicUsize,
    keys: mpsc::UnboundedSender<event::Event>,
    sends: mpsc::UnboundedSender<usize>,
) -> Result<chat::Reply, chat::Error> {
    let mut index: usize = 0;
    let mut id: usize = 0;
    let burst = time::Duration::from_millis(16);
    let mut frames = tokio::time::interval(burst);
    frames.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    while !channels.updates.is_closed() {
        if id.is_multiple_of(10) {
            frames.tick().await;
        }
        let call = id.to_string();
        let started = chat::Update::Started {
            call: call.clone(),
            name: "bash".to_owned(),
            arguments: format!(r#"{{"command":"command-{id}"}}"#),
        };
        channels.updates.send(started).await.expect("start");
        let finished = chat::Update::Finished {
            call,
            output: format!("result-{id}"),
        };
        channels.updates.send(finished).await.expect("finish");
        id += 1;
        count.store(id, atomic::Ordering::Relaxed);
        if id.is_multiple_of(INPUT_INTERVAL) && id <= 1260 {
            let key = next_key(index);
            index += 1;
            sends.send(id).expect("enqueued update");
            keys.send(key).expect("keyboard");
        }
    }
    let reply = chat::Reply {
        metrics: chat::Metrics::default(),
        revision: None,
        text: String::new(),
    };
    Ok(reply)
}

fn next_key(index: usize) -> event::Event {
    match index {
        0 | 3 => super::ctrl('1'),
        1 | 4 => super::ctrl('o'),
        2 => super::ctrl('2'),
        _ => super::press(event::KeyCode::Esc),
    }
}

fn active(display: &super::Display, label: &str) -> bool {
    let buffer = display.backend().buffer();
    let accent = ratatui::style::Color::Rgb(0x8a, 0xb4, 0xf8);
    let width = label.len();
    buffer.content().windows(width).any(|cells| {
        let letters = label.chars();
        cells
            .iter()
            .zip(letters)
            .all(|(cell, letter)| cell.fg == accent && cell.symbol().starts_with(letter))
    })
}

fn arrived(index: usize, text: &str, display: &super::Display) -> bool {
    let main = text.contains("Tools") && active(display, "1 Main") && text.contains("command-");
    match index {
        0 | 4 => main && !text.contains("result-"),
        1 | 3 => main && text.contains("result-"),
        2 => text.contains("Tools") && active(display, "2 Subagents"),
        _ => {
            text.contains("\u{2502} draft ")
                && !text.contains("Working")
                && !text.contains("2 Subagents")
                && text.contains("bash  command-")
        }
    }
}

pub async fn run(view: super::View) {
    let super::View {
        mut screen,
        mut display,
    } = view;
    let client = reqwest::Client::new();
    let directory = path::Path::new("extensions");
    let roles = roles::Roles::new();
    let window = std::num::NonZeroU32::new(272_000).expect("window");
    let parent =
        orchestration::parent(roles, window, &client, None, directory, directory).expect("parent");
    let count = atomic::AtomicUsize::new(0);
    let (keys, mut rx) = mpsc::unbounded_channel();
    let (sends, mut enqueued) = mpsc::unbounded_channel();
    let mut execution = session::execution(false);
    let mut turn = session::stream(&parent, &execution, |channels| {
        traffic(channels, &count, keys, sends)
    });
    let mut input = futures_util::stream::poll_fn(|cx| rx.poll_recv(cx).map(|key| key.map(Ok)));
    let mut sent = None;
    let mut index: usize = 0;
    let mut render = |state: &mut terminal::Screen, loading| {
        terminal::draw(&mut display, state, loading)?;
        if sent.is_none()
            && let Ok(update) = enqueued.try_recv()
        {
            sent = Some(update);
        }
        if index < 6
            && let Some(start) = sent
        {
            let text = super::frame(&display);
            if arrived(index, &text, &display) {
                let passed = count.load(atomic::Ordering::Relaxed) - start;
                assert!(
                    passed < INPUT_INTERVAL,
                    "input {index}: {passed} updates\n{text}"
                );
                index += 1;
                sent = None;
            }
        }
        Ok(())
    };
    let task = terminal::present(
        &mut render,
        &mut screen,
        &mut input,
        &mut turn,
        &mut execution,
        tokio::sync::mpsc::channel(1).1,
    );
    let completed = tokio::time::timeout(STREAM_LIMIT, task)
        .await
        .expect("navigation stalled")
        .expect("presentation");
    assert!(matches!(completed, pank::ui::TurnOutcome::Cancelled));
    assert_eq!(index, 6);
    assert!(count.load(atomic::Ordering::Relaxed) >= 1260);
    let close = session::close(turn, |_| {});
    tokio::time::timeout(STREAM_LIMIT, close)
        .await
        .expect("turn shutdown stalled");
}
