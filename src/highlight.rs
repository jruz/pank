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
        Some(lang) => code(row, &lang, colors),
        None => Line::from(row).bg(colors.code),
    }
}

pub fn scheme<'source>(value: &'source str, colors: &Palette) -> Line<'source> {
    let lang = Language {
        comment: ";",
        keywords: "and begin cond define else if lambda let map or quote set!",
    };
    code(value, &lang, colors)
}

pub fn command<'source>(value: &'source str, colors: &Palette) -> Line<'source> {
    let shell = Language {
        comment: "#",
        keywords: "case cd do done echo else export fi for if in just local then while",
    };
    let mut line = code(value, &shell, colors);
    if let Some(first) = line.spans.first_mut() {
        first.style = first.style.fg(colors.keyword);
    }
    line
}

fn prose<'source>(mut rest: &'source str, colors: &Palette) -> Line<'source> {
    let mut line = Line::default();
    let heading = rest.trim_start_matches('#');
    if heading.len() < rest.len()
        && let Some(title) = heading.strip_prefix(' ')
    {
        line = line.bold().fg(colors.accent);
        rest = title;
    }
    let trimmed = rest.trim_start();
    if let Some(item) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
    {
        let (indent, _) = rest.split_at(rest.len() - trimmed.len());
        line.push_span(indent);
        let bullet = Span::raw("\u{2022} ").fg(colors.accent);
        line.push_span(bullet);
        rest = item;
    }
    if let Some(quote) = rest.strip_prefix("> ") {
        line = line.italic().fg(colors.muted);
        line.push_span("\u{2502} ");
        rest = quote;
    }
    while let Some(index) = rest.find(['`', '*', '~', '[']) {
        let (before, suffix) = rest.split_at(index);
        line.push_span(before);
        if let Some(link) = suffix.strip_prefix('[') {
            if let Some((label, target)) = link.split_once("](")
                && !label.contains(['[', ']'])
                && let Some((url, tail)) = target.split_once(')')
            {
                let title = Span::raw(label).bold();
                let address = Span::raw(url).fg(colors.accent).underlined();
                line.push_span(title);
                line.push_span(" ");
                line.push_span(address);
                rest = tail;
                continue;
            }
            line.push_span("[");
            rest = link;
            continue;
        }
        let Some(marker) = ["**", "~~", "`", "*"]
            .into_iter()
            .find(|token| suffix.starts_with(token))
        else {
            line.push_span("~");
            let (_, tail) = suffix.split_at(1);
            rest = tail;
            continue;
        };
        let width = marker.len();
        let (_, body) = suffix.split_at(width);
        let Some((inline, tail)) = body.split_once(marker) else {
            line.push_span(marker);
            rest = body;
            continue;
        };
        let span = Span::raw(inline);
        let highlighted = match marker {
            "**" => span.bold(),
            "*" => span.italic(),
            "~~" => span.crossed_out(),
            _ => span.fg(colors.accent).bg(colors.code),
        };
        line.push_span(highlighted);
        rest = tail;
    }
    line.push_span(rest);
    line
}

fn cells(row: &str) -> impl Iterator<Item = &str> {
    row.trim().trim_matches('|').split('|').map(str::trim)
}

fn separator(row: &str) -> bool {
    row.contains('|')
        && cells(row).all(|cell| {
            let rule = cell.trim_matches(':');
            !rule.is_empty() && rule.chars().all(|ch| ch == '-')
        })
}

fn table<'source>(rows: &[&'source str], colors: &Palette, width: usize) -> Vec<Line<'source>> {
    let mut widths = Vec::new();
    let mut grid = Vec::new();
    for row in rows {
        let mut columns = Vec::new();
        for (index, cell) in cells(row).enumerate() {
            let value = prose(cell, colors);
            let size = value.width();
            if let Some(current) = widths.get_mut(index) {
                *current = size.max(*current);
            } else {
                widths.push(size);
            }
            columns.push(value);
        }
        grid.push(columns);
    }
    let total = widths.iter().sum::<usize>() + widths.len().saturating_sub(1) * 3;
    let mut lines = Vec::new();
    if total > width
        && let Some((headers, records)) = grid.split_first()
        && !records.is_empty()
    {
        for record in records {
            for (index, value) in record.iter().enumerate() {
                let mut field = Line::default();
                if let Some(header) = headers.get(index) {
                    let label = Span::raw(format!("{header}: ")).bold().fg(colors.accent);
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
                let divider = Span::raw(" \u{2502} ").fg(colors.muted);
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
                .map(|size| "\u{2500}".repeat(*size))
                .collect::<Vec<_>>()
                .join("\u{2500}\u{253c}\u{2500}");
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

pub fn reply<'source>(value: &'source str, colors: &Palette, width: usize) -> Vec<Line<'source>> {
    let mut lines = Vec::new();
    let mut fence = None;
    let mut rows = value.lines().peekable();
    while let Some(row) = rows.next() {
        if fence.is_none() && row.contains('|') && rows.peek().is_some_and(|next| separator(next)) {
            rows.next();
            let mut grid = vec![row];
            while let Some(data) =
                rows.next_if(|data| data.contains('|') && !data.trim().starts_with("```"))
            {
                grid.push(data);
            }
            let rendered = table(&grid, colors, width);
            lines.extend(rendered);
            continue;
        }
        let marker = row.trim().strip_prefix("```");
        if let Some(name) = marker
            && fence.is_none()
        {
            let label = name.trim();
            let key = label.to_ascii_lowercase();
            let lang = language(&key);
            fence = Some(lang);
            if !label.is_empty() {
                let header = Line::from(label).fg(colors.accent).bg(colors.code);
                fill(&mut lines, header, width);
            }
            continue;
        }
        if marker == Some("") {
            fence = None;
            continue;
        }
        let line = match &fence {
            Some(Some(lang)) => code(row, lang, colors),
            Some(None) => Line::from(row).bg(colors.code),
            None => {
                let text = prose(row, colors);
                lines.push(text);
                continue;
            }
        };
        fill(&mut lines, line, width);
    }
    lines
}
