use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use unicode_segmentation::UnicodeSegmentation as _;
use unicode_width::UnicodeWidthStr as _;

const CARET: &str = "\u{258f}";

pub enum Action {
    Cancel,
    Refresh,
    Submit(String),
}

#[derive(Default)]
pub struct Editor {
    cursor: usize,
    text: String,
}

impl Editor {
    pub fn draft(&self) -> &str {
        &self.text
    }

    pub fn handle(&mut self, event: Event) -> Action {
        let key = match event {
            Event::Paste(value) => {
                let lines = value.replace("\r\n", "\n").replace('\r', "\n");
                self.insert(&lines);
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
                self.insert("\n");
            }
            KeyCode::Char('j') if control => self.insert("\n"),
            KeyCode::Enter if !self.text.trim().is_empty() => {
                self.cursor = 0;
                return Action::Submit(std::mem::take(&mut self.text));
            }
            KeyCode::Char(ch) if !control => {
                self.text.insert(self.cursor, ch);
                self.cursor += ch.len_utf8();
            }
            KeyCode::Left => self.cursor = self.previous(),
            KeyCode::Right => self.cursor = self.next(),
            KeyCode::Home => {
                self.cursor = self
                    .text
                    .split_at(self.cursor)
                    .0
                    .rfind('\n')
                    .map_or(0, |index| index + 1);
            }
            KeyCode::End => {
                self.cursor += self
                    .text
                    .split_at(self.cursor)
                    .1
                    .find('\n')
                    .unwrap_or(self.text.len() - self.cursor);
            }
            KeyCode::Backspace => {
                let start = self.previous();
                self.text.replace_range(start..self.cursor, "");
                self.cursor = start;
            }
            KeyCode::Delete => {
                let end = self.next();
                self.text.replace_range(self.cursor..end, "");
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

    fn insert(&mut self, value: &str) {
        self.text.insert_str(self.cursor, value);
        self.cursor += value.len();
    }

    // Keep the extension's prefix and suffix. Only move the visual caret;
    // neither the caret nor the soft line breaks become part of a submission.
    pub fn layout(&self, mut rendered: String, width: usize) -> (String, usize) {
        let content = rendered.strip_suffix(CARET).unwrap_or(&rendered);
        let position = if let Some(start) = content.rfind(&self.text) {
            let index = start + self.cursor;
            rendered.truncate(content.len());
            rendered.insert_str(index, CARET);
            index
        } else {
            rendered.len()
        };
        let mut output = String::new();
        let mut column = 0;
        let mut row = 0;
        let mut caret = 0;
        for (index, grapheme) in rendered.grapheme_indices(true) {
            let cells = grapheme.width();
            if grapheme == "\n" {
                column = 0;
                row += 1;
            } else {
                if column > 0 && column + cells > width {
                    output.push('\n');
                    row += 1;
                    column = 0;
                }
                column += cells;
            }
            if index <= position {
                caret = row;
            }
            output.push_str(grapheme);
        }
        (output, caret)
    }

    fn next(&self) -> usize {
        let after = self.text.split_at(self.cursor).1;
        self.cursor + after.graphemes(true).next().map_or(0, str::len)
    }

    fn previous(&self) -> usize {
        let before = self.text.split_at(self.cursor).0;
        before
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(index, _)| index)
    }
    pub fn restore(&mut self, message: String) {
        self.cursor = message.len();
        self.text = message;
    }
}
