use crate::theme::Palette;
use ratatui::{
    style::Stylize as _,
    text::{Line, Span},
};

struct Language {
    comment: &'static str,
    keywords: &'static str,
}

fn language(name: &str) -> Option<Language> {
    let (comment, keywords) = match name {
        "rs" | "rust" => (
            "//",
            "as async await break const continue crate else enum fn for if impl in let loop match mod move mut pub ref return self struct super trait type use where while",
        ),
        "ts" | "tsx" | "typescript" | "js" | "jsx" | "javascript" => (
            "//",
            "as async await break case class const default else export extends for from function if import in interface let new of return switch throw type var while",
        ),
        "scm" | "scheme" | "steel" => (
            ";",
            "and begin cond define else if lambda let map or quote set!",
        ),
        "nu" | "nushell" => (
            "#",
            "def do each else export for get if in let match mut open select source use where",
        ),
        "sh" | "bash" | "zsh" | "shell" => (
            "#",
            "case cd do done echo else export fi for if in just local then while",
        ),
        "python" | "py" => (
            "#",
            "as async await class def else elif for from if import in lambda pass return try while with yield",
        ),
        "json" => ("", "true false null"),
        _ => return None,
    };
    Some(Language { comment, keywords })
}

fn quoted(rest: &str, quote: char) -> usize {
    let mut escaped = false;
    for (index, ch) in rest.char_indices().skip(1) {
        if !escaped && ch == quote {
            return index + ch.len_utf8();
        }
        escaped = !escaped && ch == '\\';
    }
    rest.len()
}

fn code<'source>(mut rest: &'source str, lang: &Language, colors: &Palette) -> Line<'source> {
    let mut line = Line::default().bg(colors.code);
    while let Some(first) = rest.chars().next() {
        if !lang.comment.is_empty() && rest.starts_with(lang.comment) {
            let comment = Span::raw(rest).fg(colors.muted);
            line.push_span(comment);
            break;
        }
        let quoted = matches!(first, '"' | '`') || first == '\'' && lang.comment != ";";
        let length = if quoted {
            self::quoted(rest, first)
        } else {
            let end = rest.find(|ch: char| !ch.is_alphanumeric() && ch != '_');
            match end {
                Some(0) => first.len_utf8(),
                Some(index) => index,
                None => rest.len(),
            }
        };
        let (token, tail) = rest.split_at(length);
        let span = Span::raw(token);
        let styled = if quoted {
            span.fg(colors.string)
        } else if first.is_ascii_digit() {
            span.fg(colors.number)
        } else if lang.keywords.split_whitespace().any(|word| word == token) {
            span.fg(colors.keyword)
        } else if first.is_alphabetic() && tail.starts_with(['(', '!']) {
            span.fg(colors.accent)
        } else {
            span
        };
        line.push_span(styled);
        rest = tail;
    }
    line
}

pub fn syntax<'source>(row: &'source str, name: &str, colors: &Palette) -> Line<'source> {
    match language(name) {
        Some(lang) => {
            let mut line = code(row, &lang, colors);
            if matches!(name, "shell" | "bash" | "sh")
                && let Some(first) = line.spans.first_mut()
            {
                first.style = first.style.fg(colors.keyword);
            }
            line
        }
        None => Line::from(row).bg(colors.code),
    }
}

pub fn cells(row: &str) -> impl Iterator<Item = &str> {
    row.trim().trim_matches('|').split('|').map(str::trim)
}

pub fn separator(row: &str) -> bool {
    row.contains('|')
        && cells(row).all(|cell| {
            let rule = cell.trim_matches(':');
            !rule.is_empty() && rule.chars().all(|ch| ch == '-')
        })
}

pub fn table(
    grid: Vec<Vec<Line<'static>>>,
    colors: &Palette,
    width: usize,
    minimum: usize,
    markers: [&str; 4],
) -> Vec<Line<'static>> {
    let [bar, rule_char, cross, label_end] = markers;
    let mut widths = Vec::new();
    for row in &grid {
        for (index, value) in row.iter().enumerate() {
            let size = value.width();
            if let Some(current) = widths.get_mut(index) {
                *current = size.max(*current);
            } else {
                widths.push(size);
            }
        }
    }
    let total = widths.iter().sum::<usize>()
        + widths.len().saturating_sub(1) * unicode_width::UnicodeWidthStr::width(bar);
    let mut lines = Vec::new();
    if total.max(minimum) > width
        && let Some((headers, records)) = grid.split_first()
        && !records.is_empty()
    {
        for record in records {
            for (index, value) in record.iter().enumerate() {
                let mut field = Line::default();
                if let Some(header) = headers.get(index) {
                    let caption = format!("{header}{label_end}");
                    let label = Span::raw(caption).bold().fg(colors.accent);
                    field.push_span(label);
                }
                let spans = value.spans.iter().cloned();
                field.spans.extend(spans);
                lines.push(field);
            }
        }
        return lines;
    }
    for (number, columns) in grid.into_iter().enumerate() {
        let mut line = Line::default();
        for (index, (cell, size)) in columns.into_iter().zip(&widths).enumerate() {
            if index > 0 {
                let symbol = bar.to_owned();
                let divider = Span::raw(symbol).fg(colors.muted);
                line.push_span(divider);
            }
            let gap = size - cell.width();
            line.spans.extend(cell.spans);
            if total <= width && index + 1 < widths.len() {
                let padding = " ".repeat(gap);
                line.push_span(padding);
            }
        }
        if number == 0 {
            let rule = widths
                .iter()
                .map(|size| rule_char.repeat(*size))
                .collect::<Vec<_>>()
                .join(cross);
            let divider = Line::from(rule).fg(colors.muted);
            let header = line.bold().fg(colors.accent);
            lines.push(header);
            lines.push(divider);
            continue;
        }
        lines.push(line);
    }
    lines
}

pub fn fill<'source>(lines: &mut Vec<Line<'source>>, mut line: Line<'source>, width: usize) {
    use unicode_width::UnicodeWidthStr as _;
    let mut used = line.width();
    if used > width && width > 0 {
        let style = line.style;
        let mut current = Line::default().style(style);
        used = 0;
        for glyph in line.styled_graphemes(style) {
            let size = glyph.symbol.width();
            if used + size > width && used > 0 {
                let gap = width.saturating_sub(used);
                let padding = " ".repeat(gap);
                current.push_span(padding);
                lines.push(current);
                current = Line::default().style(style);
                used = 0;
            }
            let symbol = glyph.symbol.to_owned();
            let span = Span::styled(symbol, glyph.style);
            current.push_span(span);
            used += size;
        }
        line = current;
    }
    let remaining = width.saturating_sub(used);
    let padding = " ".repeat(remaining);
    line.push_span(padding);
    lines.push(line);
}
