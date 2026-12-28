use unicode_segmentation::UnicodeSegmentation as _;
use unicode_width::UnicodeWidthStr as _;

const CARET: &str = "\u{258f}";

pub enum Action {
    Cancel,
    Exit,
    Refresh,
    Steer(String),
    Submit(String),
}
pub enum Shortcut {
    Command(String),
    Key {
        binding: Binding,
        consume: bool,
        latest: bool,
    },
    Palette {
        consume: bool,
    },
    SelectModel {
        action: SelectionAction,
        consume: bool,
    },
}

#[derive(Clone, Copy)]
pub enum Wheel {
    Down(std::num::NonZeroU16),
    Up(std::num::NonZeroU16),
}

pub struct SelectionAction(String);

#[derive(Default)]
pub struct Palette {
    pub offset: i64,
    pub query: Editor,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Completion {
    Accept,
    Dismiss,
    Next,
    Previous,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Binding {
    Back,
    Backspace,
    Bottom,
    Cancel,
    Chat,
    Compact,
    ConfirmExit,
    Delete,
    DeleteLineEnd,
    DeleteLineStart,
    DeleteWordLeft,
    DeleteWordRight,
    Down,
    End,
    Exit,
    Full,
    Help,
    Home,
    Ignore,
    Insert,
    Interrupt,
    Left,
    MessagesDown,
    MessagesUp,
    Newline,
    PageDown,
    PageUp,
    Queue,
    Right,
    Steer,
    StopJobs,
    StopWorkers,
    Submit,
    ToggleMouse,
    ToggleOutput,
    ToggleTurn,
    Top,
    Up,
    WordLeft,
    WordRight,
    Yank,
}

#[derive(Default)]
pub struct Editor {
    column: Option<usize>,
    cursor: usize,
    deleted: String,
    geometry: Geometry,
    text: String,
}

#[derive(Default)]
pub struct Geometry {
    prefix: String,
    width: usize,
}

struct Cell<'text> {
    break_before: bool,
    column: usize,
    grapheme: &'text str,
    index: usize,
    row: usize,
}

#[must_use]
pub fn selection_name(action: &SelectionAction) -> &str {
    &action.0
}

#[must_use]
pub fn draft(editor: &Editor) -> &str {
    &editor.text
}

#[must_use]
pub fn token(editor: &Editor) -> (&str, bool) {
    let before = editor.text.split_at(editor.cursor).0;
    let prefix = match before.rsplit_once(char::is_whitespace) {
        Some((_, last)) => last,
        None => before,
    };
    (prefix, prefix.len() == before.len())
}

pub fn complete(editor: &mut Editor, value: &str) {
    let start = editor.cursor - token(editor).0.len();
    let after = editor.text.split_at(editor.cursor).1;
    let rest = after.trim_start_matches(|ch: char| !ch.is_whitespace());
    let end = editor.text.len() - rest.len();
    editor.text.replace_range(start..end, value);
    editor.cursor = start + value.len();
    editor.column = None;
}

pub fn binding(name: &str) -> Result<Shortcut, String> {
    let (action, consume) = match name.strip_prefix("consume:") {
        Some(value) => (value, true),
        None => (name, false),
    };
    if action == "palette" {
        return Ok(Shortcut::Palette { consume });
    }
    if let Some(command) = action.strip_prefix("command:/") {
        let command = format!("/{command}");
        let shortcut = Shortcut::Command(command);
        return Ok(shortcut);
    }
    if let Some(command) = action.strip_prefix("select-model:") {
        if command.trim().is_empty() {
            let error = String::from("Missing model selection action");
            return Err(error);
        }
        let command = command.to_owned();
        let selection = SelectionAction(command);
        let shortcut = Shortcut::SelectModel {
            action: selection,
            consume,
        };
        return Ok(shortcut);
    }
    let (key, latest) = match action.strip_prefix("latest:") {
        Some(key) => (key, true),
        None => (action, false),
    };
    let binding = clap::ValueEnum::from_str(key, false)?;
    Ok(Shortcut::Key {
        binding,
        consume,
        latest,
    })
}

pub fn take(editor: &mut Editor) -> String {
    editor.column = None;
    editor.cursor = 0;
    std::mem::take(&mut editor.text)
}

pub fn handle(editor: &mut Editor, binding: Binding, key: &str) -> Action {
    if !matches!(binding, Binding::Up | Binding::Down) {
        editor.column = None;
    }
    match binding {
        Binding::Newline => insert(editor, "\n"),
        Binding::Submit if !editor.text.trim().is_empty() => {
            let message = take(editor);
            return Action::Submit(message);
        }
        Binding::Insert => insert(editor, key),
        Binding::Left => editor.cursor = previous(editor),
        Binding::Right => editor.cursor = next(editor),
        Binding::Home => editor.cursor = line_start(editor),
        Binding::End => editor.cursor = line_end(editor),
        Binding::WordLeft => editor.cursor = word_left(editor),
        Binding::WordRight => editor.cursor = word_right(editor),
        Binding::Up | Binding::Down => vertical(editor, binding),
        Binding::DeleteLineStart => {
            let start = line_start(editor);
            delete(editor, start..editor.cursor);
        }
        Binding::DeleteLineEnd => {
            let end = line_end(editor);
            delete(editor, editor.cursor..end);
        }
        Binding::DeleteWordLeft => {
            let start = word_left(editor);
            delete(editor, start..editor.cursor);
        }
        Binding::DeleteWordRight => {
            let end = word_right(editor);
            delete(editor, editor.cursor..end);
        }
        Binding::Yank => {
            let deleted = editor.deleted.clone();
            insert(editor, &deleted);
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
        Binding::Back
        | Binding::Bottom
        | Binding::Cancel
        | Binding::Chat
        | Binding::Compact
        | Binding::ConfirmExit
        | Binding::Interrupt
        | Binding::StopJobs
        | Binding::StopWorkers
        | Binding::Exit
        | Binding::Full
        | Binding::Help
        | Binding::Ignore
        | Binding::MessagesDown
        | Binding::MessagesUp
        | Binding::PageDown
        | Binding::PageUp
        | Binding::Queue
        | Binding::Steer
        | Binding::ToggleMouse
        | Binding::ToggleOutput
        | Binding::ToggleTurn
        | Binding::Submit
        | Binding::Top => {}
    }
    Action::Refresh
}

pub fn insert(editor: &mut Editor, value: &str) {
    editor.column = None;
    editor.text.insert_str(editor.cursor, value);
    editor.cursor += value.len();
}

fn delete(editor: &mut Editor, range: std::ops::Range<usize>) {
    if range.is_empty() {
        return;
    }
    editor.cursor = range.start;
    editor.deleted = editor.text.drain(range).collect();
}

fn line_start(editor: &Editor) -> usize {
    let before = editor.text.split_at(editor.cursor).0;
    before.rfind('\n').map_or(0, |index| index + 1)
}

fn line_end(editor: &Editor) -> usize {
    let after = editor.text.split_at(editor.cursor).1;
    match after.find('\n') {
        Some(end) => editor.cursor + end,
        None => editor.text.len(),
    }
}

fn separator(ch: char) -> bool {
    ch.is_whitespace() || ch.is_ascii_punctuation()
}

fn word_left(editor: &Editor) -> usize {
    let before = editor.text.split_at(editor.cursor).0;
    let word = before.trim_end_matches(separator);
    word.trim_end_matches(|ch| !separator(ch)).len()
}

fn word_right(editor: &Editor) -> usize {
    let after = editor.text.split_at(editor.cursor).1;
    let word = after.trim_start_matches(separator);
    let rest = word.trim_start_matches(|ch| !separator(ch));
    editor.text.len() - rest.len()
}

fn cells(content: &str, width: usize) -> (Vec<Cell<'_>>, (usize, usize)) {
    let mut column = 0;
    let mut row = 0;
    let mut cells = Vec::new();
    for (index, grapheme) in content.grapheme_indices(true) {
        let size = grapheme.width();
        let break_before = column > 0 && column + size > width;
        if break_before {
            row += 1;
            column = 0;
        }
        let cell = Cell {
            break_before,
            column,
            grapheme,
            index,
            row,
        };
        cells.push(cell);
        if grapheme == "\n" {
            column = 0;
            row += 1;
        } else {
            column += size;
        }
    }
    let end = if column >= width {
        (row + 1, 0)
    } else {
        (row, column)
    };
    (cells, end)
}

fn vertical(editor: &mut Editor, binding: Binding) {
    let start = editor.geometry.prefix.len();
    let content = format!("{}{}", editor.geometry.prefix, editor.text);
    let (cells, end) = cells(&content, editor.geometry.width);
    let last = std::iter::once((content.len(), end.0, end.1));
    let positions = cells
        .iter()
        .map(|cell| (cell.index, cell.row, cell.column))
        .chain(last)
        .filter(|(index, _, _)| *index >= start)
        .collect::<Vec<_>>();
    let cursor = start + editor.cursor;
    let Some((_, row, column)) = positions.iter().find(|(index, _, _)| *index == cursor) else {
        return;
    };
    let goal = match editor.column {
        Some(preferred) => preferred,
        None => *column,
    };
    let target = if matches!(binding, Binding::Up) {
        row.checked_sub(1)
    } else {
        row.checked_add(1)
    };
    let line = positions.iter().filter(|(_, y, _)| Some(*y) == target);
    let nearest = line.min_by_key(|(_, _, x)| (*x > goal, x.abs_diff(goal)));
    if let Some((index, _, _)) = nearest {
        editor.column = Some(goal);
        editor.cursor = index - start;
    }
}

fn unmarked(rendered: &str) -> &str {
    match rendered.strip_suffix(CARET) {
        Some(prefix) => prefix,
        None => rendered,
    }
}

#[must_use]
pub fn geometry(editor: &Editor, rendered: &str, width: usize) -> Geometry {
    let content = unmarked(rendered);
    let prefix = match content.rfind(&editor.text) {
        Some(start) => content.split_at(start).0.to_owned(),
        None => String::new(),
    };
    Geometry { prefix, width }
}

pub fn arrange(editor: &mut Editor, geometry: Geometry) {
    editor.geometry = geometry;
}

#[must_use]
pub fn layout(editor: &Editor, rendered: &str, width: usize) -> (String, usize, usize) {
    let content = unmarked(rendered);
    let position = match content.rfind(&editor.text) {
        Some(start) => start + editor.cursor,
        None => content.len(),
    };
    let (cells, end) = cells(content, width);
    let caret = match cells.iter().rfind(|cell| cell.index <= position) {
        Some(cell) if position < content.len() => (cell.row, cell.column),
        _ => end,
    };
    let output = cells
        .iter()
        .flat_map(|cell| [if cell.break_before { "\n" } else { "" }, cell.grapheme])
        .collect();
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
    editor.column = None;
    editor.cursor = message.len();
    editor.text = message;
}
