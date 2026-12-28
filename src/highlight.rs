use crate::theme::{Palette, Syntax};
use ratatui::{
    style::Style,
    text::{Line, Span},
};

enum Properties {
    Identifier,
    None,
    Quoted,
}

struct Language<'name> {
    comment: &'static str,
    keywords: &'static str,
    name: &'name str,
    properties: Properties,
}

fn language(name: &str) -> Option<Language<'_>> {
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
        "css" => ("/*", ""),
        "json" => ("", "true false null"),
        _ => return None,
    };
    let properties = match name {
        "css" => Properties::Identifier,
        "json" => Properties::Quoted,
        _ => Properties::None,
    };
    Some(Language {
        comment,
        keywords,
        name,
        properties,
    })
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

fn token_end(rest: &str, lang: &Language<'_>, first: char) -> usize {
    let symbol = |ch: char| match lang.comment {
        ";" => !ch.is_whitespace() && !"()[]{}\";".contains(ch),
        "/*" => ch.is_alphanumeric() || matches!(ch, '_' | '-'),
        _ => ch.is_alphanumeric() || ch == '_',
    };
    if !symbol(first) {
        return first.len_utf8();
    }
    match rest.find(|ch| !symbol(ch)) {
        Some(end) => end,
        None => rest.len(),
    }
}

fn type_name(token: &str, language: &str) -> bool {
    match language {
        "rs" | "rust" => {
            matches!(
                token,
                "bool"
                    | "char"
                    | "str"
                    | "f32"
                    | "f64"
                    | "isize"
                    | "usize"
                    | "i8"
                    | "i16"
                    | "i32"
                    | "i64"
                    | "i128"
                    | "u8"
                    | "u16"
                    | "u32"
                    | "u64"
                    | "u128"
            ) || token.starts_with(char::is_uppercase)
        }
        "ts" | "tsx" | "typescript" => {
            matches!(
                token,
                "boolean" | "string" | "number" | "unknown" | "void" | "never" | "bigint"
            ) || token.starts_with(char::is_uppercase)
        }
        _ => false,
    }
}

fn symbol_style(
    lang: &Language<'_>,
    syntax: &Syntax,
    token: &str,
    tail: &str,
    head: bool,
) -> Style {
    let css = matches!(lang.properties, Properties::Identifier);
    let identifier = token.starts_with(char::is_alphabetic) || token.starts_with('_');
    if css && (identifier || token.starts_with("--")) && tail.trim_start().starts_with(':') {
        return syntax.property;
    }
    if lang.keywords.split_whitespace().any(|word| word == token) {
        return syntax.keyword;
    }
    if matches!(lang.name, "sh" | "shell" | "bash" | "zsh") {
        return Style::new();
    }
    if token.chars().all(|ch| "+-*/%<>=!&|^~?".contains(ch)) {
        return syntax.operator;
    }
    if "()[]{}.,:;".contains(token) {
        return syntax.punctuation;
    }
    if type_name(token, lang.name) {
        return syntax.type_name;
    }
    if head || (token.starts_with(char::is_alphabetic) && tail.starts_with(['(', '!'])) {
        return syntax.function;
    }
    if css && token.starts_with("--") {
        return syntax.variable;
    }
    if !css && lang.comment != "#" && identifier {
        return syntax.variable;
    }
    Style::new()
}

fn code<'source>(mut rest: &'source str, lang: &Language<'_>, colors: &Palette) -> Line<'source> {
    let mut line = Line::default();
    let mut head = false;
    while let Some(first) = rest.chars().next() {
        if !lang.comment.is_empty() && rest.starts_with(lang.comment) {
            let comment = Span::styled(rest, colors.syntax.comment);
            line.push_span(comment);
            break;
        }
        let quoted = matches!(first, '"' | '`') || first == '\'' && lang.comment != ";";
        let length = if quoted {
            self::quoted(rest, first)
        } else {
            token_end(rest, lang, first)
        };
        let (token, tail) = rest.split_at(length);
        let span = Span::raw(token);
        let styled = if first.is_whitespace() {
            span
        } else if quoted
            && matches!(lang.properties, Properties::Quoted)
            && tail.trim_start().starts_with(':')
        {
            span.style(colors.syntax.property)
        } else if quoted {
            span.style(colors.syntax.string)
        } else if first.is_ascii_digit() {
            span.style(colors.syntax.number)
        } else {
            let style = symbol_style(lang, &colors.syntax, token, tail, head);
            span.style(style)
        };
        line.push_span(styled);
        if !first.is_whitespace() {
            head = lang.comment == ";" && first == '(';
        }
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
                first.style = colors.syntax.keyword;
            }
            line
        }
        None => Line::from(row),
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
                    let label = Span::styled(caption, colors.table_header);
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
                let divider = Span::styled(symbol, colors.table_border);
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
            let divider = Line::styled(rule, colors.table_border);
            let header = line.style(colors.table_header);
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
