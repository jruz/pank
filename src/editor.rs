use unicode_segmentation::UnicodeSegmentation as _;
use unicode_width::UnicodeWidthStr as _;

const CARET: &str = "\u{258f}";

pub enum Action {
    Cancel,
    Exit,
    Job(String),
    Refresh,
    Steer(String),
    Submit(String),
}
#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Binding {
    Backspace,
    Bottom,
    Cancel,
    Chat,
    Compact,
    ConfirmExit,
    Delete,
    Down,
    End,
    Exit,
    Full,
    Home,
    Ignore,
    Insert,
    Interrupt,
    Left,
    Newline,
    PageDown,
    PageUp,
    Right,
    Steer,
    StopJobs,
    StopWorkers,
    Submit,
    ToggleMouse,
    ToggleOutput,
    Top,
    Up,
}

#[derive(Default)]
pub struct Editor {
    cursor: usize,
    text: String,
}

#[must_use]
pub fn draft(editor: &Editor) -> &str {
    &editor.text
}

pub fn binding(name: &str) -> Result<Binding, String> {
    let action = match name.strip_prefix("consume:") {
        Some(value) => value,
        None => name,
    };
    clap::ValueEnum::from_str(action, false)
}

pub fn take(editor: &mut Editor) -> String {
    editor.cursor = 0;
    std::mem::take(&mut editor.text)
}

pub fn handle(editor: &mut Editor, binding: Binding, key: &str) -> Action {
    match binding {
        Binding::Newline => insert(editor, "\n"),
        Binding::Submit if !editor.text.trim().is_empty() => {
            editor.cursor = 0;
            let message = std::mem::take(&mut editor.text);
            return Action::Submit(message);
        }
        Binding::Insert => insert(editor, key),
        Binding::Left => editor.cursor = previous(editor),
        Binding::Right => editor.cursor = next(editor),
        Binding::Home => {
            editor.cursor = editor
                .text
                .split_at(editor.cursor)
                .0
                .rfind('\n')
                .map_or(0, |index| index + 1);
        }
        Binding::End => {
            let after = editor.text.split_at(editor.cursor).1;
            editor.cursor += match after.find('\n') {
                Some(end) => end,
                None => after.len(),
            };
        }
        Binding::Backspace => {
            let start = previous(editor);
            editor.text.replace_range(start..editor.cursor, "");
            editor.cursor = start;
        }
        Binding::Delete => {
            let end = next(editor);
            editor.text.replace_range(editor.cursor..end, "");
        }
        Binding::Bottom
        | Binding::Cancel
        | Binding::Chat
        | Binding::Compact
        | Binding::ConfirmExit
        | Binding::Interrupt
        | Binding::StopJobs
        | Binding::StopWorkers
        | Binding::Exit
        | Binding::Down
        | Binding::Full
        | Binding::Ignore
        | Binding::PageDown
        | Binding::PageUp
        | Binding::Steer
        | Binding::ToggleMouse
        | Binding::ToggleOutput
        | Binding::Submit
        | Binding::Top
        | Binding::Up => {}
    }
    Action::Refresh
}

pub fn insert(editor: &mut Editor, value: &str) {
    editor.text.insert_str(editor.cursor, value);
    editor.cursor += value.len();
}

#[must_use]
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
