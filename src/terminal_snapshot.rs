use crate::selection;
use crate::ui_control::{Capture, Scope};
use ratatui::{
    buffer,
    layout::Rect,
    style::{Color, Modifier},
};

type Run = (u16, u16, u16, String, String);

#[derive(serde::Serialize)]
struct Snapshot {
    #[serde(skip_serializing_if = "Option::is_none")]
    colors: Option<Vec<Run>>,
    height: u16,
    text: String,
    width: u16,
}

fn colors(cell: &buffer::Cell) -> (Color, Color) {
    if cell.modifier.contains(Modifier::REVERSED) {
        (cell.bg, cell.fg)
    } else {
        (cell.fg, cell.bg)
    }
}

fn runs(row: u16, width: u16, cells: &[buffer::Cell], output: &mut Vec<Run>) {
    let mut visible = selection::visible(cells, 0).peekable();
    while let Some((start, cell)) = visible.next() {
        let pair = colors(cell);
        while visible.next_if(|(_, next)| colors(next) == pair).is_some() {}
        let end = visible.peek().map_or(width, |(column, _)| *column);
        let (fg, bg) = pair;
        output.push((row, start, end - start, fg.to_string(), bg.to_string()));
    }
}

pub fn render(
    capture: &Capture,
    frame: &buffer::Buffer,
    modal: Option<Rect>,
) -> Result<String, String> {
    let area = match capture.scope {
        Some(Scope::Modal) => modal
            .filter(|rect| !rect.is_empty())
            .ok_or("No visible modal")?,
        None | Some(Scope::Screen) => frame.area,
    };
    if area.is_empty() {
        let reason = "Empty terminal".to_owned();
        return Err(reason);
    }
    let mut text = String::new();
    let mut metadata = Vec::new();
    for line in area.rows() {
        let row = line.y - area.y;
        if row > 0 {
            text.push('\n');
        }
        let start = frame.index_of(line.x, line.y);
        let end = start + usize::from(line.width);
        let cells = frame
            .content
            .get(start..end)
            .ok_or("Invalid snapshot bounds")?;
        let mut content = String::new();
        for (_, cell) in selection::visible(cells, 0) {
            let symbol = cell.symbol();
            if cell.modifier.contains(Modifier::HIDDEN) {
                let width = unicode_width::UnicodeWidthStr::width(symbol);
                let spaces = std::iter::repeat_n(' ', width);
                content.extend(spaces);
            } else {
                let visible = symbol.chars().filter(|ch| !ch.is_control());
                content.extend(visible);
            }
        }
        let trimmed = content.trim_end_matches(' ');
        text.push_str(trimmed);
        if capture.colors {
            runs(row, line.width, cells, &mut metadata);
        }
    }
    let snapshot = Snapshot {
        colors: capture.colors.then_some(metadata),
        height: area.height,
        text,
        width: area.width,
    };
    serde_json::to_string(&snapshot).map_err(|error| error.to_string())
}
