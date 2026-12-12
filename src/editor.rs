use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use unicode_segmentation::UnicodeSegmentation as _;
use unicode_width::UnicodeWidthStr as _;

const CARET: &str = "\u{258f}";

pub enum Action {
    Cancel,
    Job(String),
    Refresh,
    Submit(String),
}

#[derive(Default)]
pub struct Editor {
    cursor: usize,
    text: String,
}

pub fn draft(editor: &Editor) -> &str {
    &editor.text
}

pub fn handle(editor: &mut Editor, event: Event) -> Action {
    let key = match event {
        Event::Paste(value) => {
            let lines = value.replace("\r\n", "\n").replace('\r', "\n");
            insert(editor, &lines);
            return Action::Refresh;
        }
        Event::Key(key) if key.kind != KeyEventKind::Release => key,
        Event::FocusGained
        | Event::FocusLost
        | Event::Key(_)
        | Event::Mouse(_)
        | Event::Resize(..) => return Action::Refresh,
    };
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Char('c') if control => return Action::Cancel,
        KeyCode::Enter
            if key
                .modifiers
                .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) =>
        {
            insert(editor, "\n");
        }
        KeyCode::Char('j') if control => insert(editor, "\n"),
        KeyCode::Enter if !editor.text.trim().is_empty() => {
            editor.cursor = 0;
            let message = std::mem::take(&mut editor.text);
            return Action::Submit(message);
        }
        KeyCode::Char(ch) if !control => {
            editor.text.insert(editor.cursor, ch);
            editor.cursor += ch.len_utf8();
        }
        KeyCode::Left => editor.cursor = previous(editor),
        KeyCode::Right => editor.cursor = next(editor),
        KeyCode::Home => {
            editor.cursor = editor
                .text
                .split_at(editor.cursor)
                .0
                .rfind('\n')
                .map_or(0, |index| index + 1);
        }
        KeyCode::End => {
            let after = editor.text.split_at(editor.cursor).1;
            editor.cursor += match after.find('\n') {
                Some(end) => end,
                None => after.len(),
            };
        }
        KeyCode::Backspace => {
            let start = previous(editor);
            editor.text.replace_range(start..editor.cursor, "");
            editor.cursor = start;
        }
        KeyCode::Delete => {
            let end = next(editor);
            editor.text.replace_range(editor.cursor..end, "");
        }
        KeyCode::Up
        | KeyCode::Down
        | KeyCode::PageUp
        | KeyCode::PageDown
        | KeyCode::Tab
        | KeyCode::BackTab
        | KeyCode::Insert
        | KeyCode::F(_)
        | KeyCode::Char(_)
        | KeyCode::Enter
        | KeyCode::Null
        | KeyCode::Esc
        | KeyCode::CapsLock
        | KeyCode::ScrollLock
        | KeyCode::NumLock
        | KeyCode::PrintScreen
        | KeyCode::Pause
        | KeyCode::Menu
        | KeyCode::KeypadBegin
        | KeyCode::Media(_)
        | KeyCode::Modifier(_) => {}
    }
    Action::Refresh
}

fn insert(editor: &mut Editor, value: &str) {
    editor.text.insert_str(editor.cursor, value);
    editor.cursor += value.len();
}

pub fn layout(editor: &Editor, rendered: &str, width: usize) -> (String, usize, usize) {
    let content = match rendered.strip_suffix(CARET) {
        Some(prefix) => prefix,
        None => rendered,
    };
    let position = match content.rfind(&editor.text) {
        Some(start) => start + editor.cursor,
        None => content.len(),
    };
    let mut output = String::new();
    let mut column = 0;
    let mut row = 0;
    let mut caret = (0, 0);
    for (index, grapheme) in content.grapheme_indices(true) {
        let cells = grapheme.width();
        if column > 0 && column + cells > width {
            output.push('\n');
            row += 1;
            column = 0;
        }
        if index <= position {
            caret = (row, column);
        }
        if grapheme == "\n" {
            column = 0;
            row += 1;
        } else {
            column += cells;
        }
        output.push_str(grapheme);
    }
    if position == content.len() {
        caret = (row, column);
    }
    if caret.1 >= width {
        caret = (caret.0 + 1, 0);
    }
    (output, caret.0, caret.1)
}

fn next(editor: &Editor) -> usize {
    let after = editor.text.split_at(editor.cursor).1;
    editor.cursor + after.graphemes(true).next().map_or(0, str::len)
}

fn previous(editor: &Editor) -> usize {
    let before = editor.text.split_at(editor.cursor).0;
    before
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(index, _)| index)
}
pub fn restore(editor: &mut Editor, message: String) {
    editor.cursor = message.len();
    editor.text = message;
}
