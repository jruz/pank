use crossterm::event;
use pank::{chat, orchestration, roles, session, terminal};
use std::{path, sync::atomic, time};
use tokio::sync::mpsc;

const INPUT_LIMIT: time::Duration = time::Duration::from_millis(500);
const STREAM_LIMIT: time::Duration = time::Duration::from_secs(8);

async fn traffic(
    channels: session::Channels,
    count: &atomic::AtomicUsize,
    keys: mpsc::UnboundedSender<event::Event>,
    timestamps: mpsc::UnboundedSender<time::Instant>,
) -> Result<chat::Reply, chat::Error> {
    let mut index: usize = 0;
    let mut id: usize = 0;
    while !channels.updates.is_closed() {
        let call = id.to_string();
        let started = chat::Update::Started {
            call: call.clone(),
            name: "shell".to_owned(),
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
        if id.is_multiple_of(180) && id <= 1260 {
            let key = next_key(index);
            index += 1;
            let start = time::Instant::now();
            timestamps.send(start).expect("enqueue time");
            keys.send(key).expect("keyboard");
        }
    }
    let reply = chat::Reply {
        metrics: chat::Metrics::default(),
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

fn arrived(index: usize, text: &str) -> bool {
    let main = text.contains("Tools \u{b7} Main") && text.contains("command-");
    match index {
        0 | 4 => main && !text.contains("result-"),
        1 | 3 => main && text.contains("result-"),
        2 => text.contains("Tools \u{b7} Subagents"),
        _ => {
            text.contains("\u{2502} draft ")
                && text.contains("Working")
                && !text.contains("command-")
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
    let parent = orchestration::parent(roles, &client, None, directory, directory).expect("parent");
    let count = atomic::AtomicUsize::new(0);
    let (keys, mut rx) = mpsc::unbounded_channel();
    let (timestamps, mut times) = mpsc::unbounded_channel();
    let mut execution = session::execution(false);
    let mut turn = session::stream(&parent, &execution, |channels| {
        traffic(channels, &count, keys, timestamps)
    });
    let mut input = futures_util::stream::poll_fn(|cx| rx.poll_recv(cx).map(|key| key.map(Ok)));
    let mut sent = None;
    let mut index: usize = 0;
    let mut render = |state: &mut terminal::Screen, loading| {
        terminal::draw(&mut display, state, loading)?;
        if sent.is_none()
            && let Ok(timestamp) = times.try_recv()
        {
            sent = Some(timestamp);
        }
        if index < 6
            && let Some(start) = sent
        {
            let text = super::frame(&display);
            if arrived(index, &text) {
                let latency = time::Instant::now().duration_since(start);
                assert!(latency < INPUT_LIMIT, "input {index}: {latency:?}");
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
