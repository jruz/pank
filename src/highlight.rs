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
    if let Some(item) = rest.strip_prefix("- ").or_else(|| rest.strip_prefix("* ")) {
        let bullet = Span::raw("\u{2022} ").fg(colors.accent);
        line.push_span(bullet);
        rest = item;
    }
    if let Some(quote) = rest.strip_prefix("> ") {
        line = line.italic().fg(colors.muted);
        line.push_span("\u{2502} ");
        rest = quote;
    }
    while let Some(index) = rest.find(['`', '*', '~']) {
        let (before, suffix) = rest.split_at(index);
        line.push_span(before);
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

pub fn reply<'source>(value: &'source str, colors: &Palette) -> Vec<Line<'source>> {
    let mut lines = Vec::new();
    let mut fence = None;
    for row in value.lines() {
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
                lines.push(header);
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
            None => prose(row, colors),
        };
        lines.push(line);
    }
    lines
}
