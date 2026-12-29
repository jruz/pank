use crate::{highlight, theme::Palette};
use pank_gleam::contracts::chat;
use ratatui::{
    layout::{Margin, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Block, Clear, Paragraph, Wrap},
};
use serde_json::Value;
use std::collections::BTreeMap;
use steel::{
    rvals::SteelVal,
    steel_vm::{engine::Engine, register_fn::RegisterFn as _},
};

pub const ROLES: &[(&str, Role)] = &[
    ("accent", Role::Accent),
    ("bold", Role::Bold),
    ("code", Role::Code),
    ("error", Role::Error),
    ("italic", Role::Italic),
    ("muted", Role::Muted),
    ("number", Role::Number),
    ("panel", Role::Panel),
    ("strike", Role::Strike),
    ("string", Role::String),
    ("text", Role::Text),
    ("underline", Role::Underline),
    ("warning", Role::Warning),
];

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Invalid UI action: {0}")]
    Action(String),
    #[error(transparent)]
    Dimension(#[from] std::num::TryFromIntError),
    #[error("Expected a UI action or text")]
    Shape,
}

pub type Destinations = std::collections::HashMap<ratatui::style::Color, String>;

pub struct Document {
    pub destinations: Destinations,
    pub lines: Vec<Line<'static>>,
}

pub struct Panel<'text> {
    pub help: &'text str,
    pub spacing: &'text str,
    pub title: &'text str,
}

#[derive(Clone, Copy)]
pub enum Start {
    Bottom,
    Reveal { item: usize, top: Row },
    Row(Row),
}

#[derive(Clone, Copy)]
pub struct Row {
    pub item: usize,
    pub offset: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Accent,
    Bold,
    Code,
    Error,
    Italic,
    Muted,
    Number,
    Panel,
    Strike,
    String,
    Text,
    Underline,
    Warning,
}

struct List<Card> {
    card: Card,
    cards: BTreeMap<usize, (Paragraph<'static>, usize)>,
    count: usize,
    width: u16,
}

fn string(value: &str) -> SteelVal {
    let owned = value.to_owned();
    let text = owned.into();
    SteelVal::StringV(text)
}

fn list(items: impl Iterator<Item = SteelVal>) -> SteelVal {
    let values = items.collect();
    SteelVal::ListV(values)
}

pub fn data(value: &Value) -> SteelVal {
    match value {
        Value::String(text) => string(text),
        Value::Bool(flag) => SteelVal::BoolV(*flag),
        Value::Number(number) => {
            let digits = number.to_string();
            string(&digits)
        }
        Value::Null => SteelVal::BoolV(false),
        Value::Array(values) => {
            let items = values.iter().map(data);
            list(items)
        }
        Value::Object(fields) => {
            let pairs = fields.iter().map(|(key, item)| {
                let pair = [string(key), data(item)].into_iter();
                list(pair)
            });
            list(pairs)
        }
    }
}

pub fn markdown_blocks(source: &str) -> Vec<chat::MarkdownBlock> {
    let mut language = None;
    let mut blocks = Vec::new();
    let mut rows = source.lines().peekable();
    while let Some(row) = rows.next() {
        let trimmed = row.trim_start();
        let block = if language.is_none()
            && row.contains('|')
            && rows.peek().is_some_and(|next| highlight::separator(next))
        {
            rows.next();
            let cells = |line: &str| highlight::cells(line).map(parse_inline).collect::<Vec<_>>();
            let mut grid = vec![cells(row)];
            while let Some(next) =
                rows.next_if(|next| next.contains('|') && !next.trim().starts_with("```"))
            {
                let row_cells = cells(next);
                grid.push(row_cells);
            }
            chat::MarkdownBlock::Table(grid)
        } else if let Some(tag) = trimmed.strip_prefix("```")
            && language.is_none()
        {
            let name = tag.trim().to_ascii_lowercase();
            language = Some(name);
            let opening = tag.to_owned();
            chat::MarkdownBlock::CodeOpen(opening)
        } else if trimmed.trim_end() == "```" {
            language = None;
            chat::MarkdownBlock::CodeClose
        } else if let Some(name) = &language {
            chat::MarkdownBlock::CodeLine {
                language: name.clone(),
                code: row.to_owned(),
            }
        } else if let Some(title) = trimmed.trim_start_matches('#').strip_prefix(' ') {
            let level = trimmed.len() - title.len() - 1;
            chat::MarkdownBlock::Heading {
                level,
                content: parse_inline(title),
            }
        } else if let Some(quote) = trimmed.strip_prefix("> ") {
            let content = parse_inline(quote);
            chat::MarkdownBlock::Quote(content)
        } else if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            let (indent, _) = row.split_at(row.len() - trimmed.len());
            chat::MarkdownBlock::Item {
                indent: indent.to_owned(),
                content: parse_inline(item),
            }
        } else {
            let content = parse_inline(row);
            chat::MarkdownBlock::Paragraph(content)
        };
        blocks.push(block);
    }
    blocks
}

fn destination(source: &str) -> Option<(&str, &str)> {
    let mut depth = 0_usize;
    for (index, ch) in source.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' if depth == 0 => {
                let (url, end) = source.split_at(index);
                return Some((url, end.strip_prefix(')')?));
            }
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

fn web(source: &str) -> bool {
    source
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("http://"))
        || source
            .get(..8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("https://"))
}

fn plain_url(source: &str) -> &str {
    let mut depth = 0_usize;
    let url = match source.split_once(|ch: char| match ch {
        '(' => {
            depth += 1;
            false
        }
        ')' if depth > 0 => {
            depth -= 1;
            false
        }
        ')' | '<' | '>' | '"' | '\u{60}' => true,
        _ => ch.is_whitespace() || ch.is_control(),
    }) {
        Some((url, _)) => url,
        None => source,
    };
    url.trim_end_matches(['.', ',', ';', ':', '!', '?', ']', '}', '\''])
}

fn next_inline(source: &str) -> Option<usize> {
    source.char_indices().find_map(|(index, ch)| {
        let (before, suffix) = source.split_at(index);
        let special = matches!(ch, '\u{60}' | '*' | '~' | '[');
        let link =
            matches!(ch, 'h' | 'H') && web(suffix) && !before.ends_with(char::is_alphanumeric);
        (special || link).then_some(index)
    })
}

fn parse_inline(mut rest: &str) -> Vec<chat::Inline> {
    let mut nodes = Vec::new();
    while let Some(index) = next_inline(rest) {
        let (before, suffix) = rest.split_at(index);
        if !before.is_empty() {
            let plain_text = before.to_owned();
            let item = chat::Inline::Plain(plain_text);
            nodes.push(item);
        }
        if web(suffix) {
            let url = plain_url(suffix);
            let length = url.len();
            let (_, tail) = suffix.split_at(length);
            let owned_url = url.to_owned();
            let item = chat::Inline::Url(owned_url);
            nodes.push(item);
            rest = tail;
            continue;
        }
        if let Some(link) = suffix.strip_prefix('[')
            && let Some((label, target)) = link.split_once("](")
            && !label.contains(['[', ']'])
            && let Some((url, tail)) = destination(target)
        {
            nodes.push(chat::Inline::Link {
                label: label.to_owned(),
                url: url.to_owned(),
            });
            rest = tail;
            continue;
        }
        if let Some(marker) = ["**", "~~", "`", "*"]
            .into_iter()
            .find(|token| suffix.starts_with(token))
            && let Some(body) = suffix.strip_prefix(marker)
            && let Some((value, tail)) = body.split_once(marker)
        {
            let node = match marker {
                "**" => {
                    let inner = parse_inline(value);
                    chat::Inline::Bold(inner)
                }
                "*" => {
                    let inner = parse_inline(value);
                    chat::Inline::Italic(inner)
                }
                "~~" => {
                    let text = value.to_owned();
                    chat::Inline::Strike(text)
                }
                _ => {
                    let text = value.to_owned();
                    chat::Inline::InlineCode(text)
                }
            };
            nodes.push(node);
            rest = tail;
            continue;
        }
        let (literal, tail) = suffix.split_at(1);
        let text = literal.to_owned();
        let item = chat::Inline::Plain(text);
        nodes.push(item);
        rest = tail;
    }
    let final_text = rest.to_owned();
    let tail_item = chat::Inline::Plain(final_text);
    nodes.push(tail_item);
    nodes
}

fn measured<Card>(list: &mut List<Card>, item: usize) -> usize
where
    Card: FnMut(usize) -> Vec<Line<'static>>,
{
    if let Some((_, height)) = list.cards.get(&item) {
        return *height;
    }
    let lines = (list.card)(item);
    let body = Paragraph::new(lines).wrap(Wrap { trim: false });
    let height = body.line_count(list.width);
    list.cards.insert(item, (body, height));
    height
}

fn raise<Card>(list: &mut List<Card>, mut row: Row, mut distance: usize) -> Row
where
    Card: FnMut(usize) -> Vec<Line<'static>>,
{
    while distance > row.offset && row.item > 0 {
        distance -= row.offset;
        row.item -= 1;
        row.offset = measured(list, row.item);
    }
    row.offset = row.offset.saturating_sub(distance);
    row
}

fn lower<Card>(list: &mut List<Card>, mut row: Row, mut distance: usize) -> Row
where
    Card: FnMut(usize) -> Vec<Line<'static>>,
{
    while row.item < list.count {
        let remaining = measured(list, row.item).saturating_sub(row.offset);
        if distance < remaining {
            row.offset += distance;
            return row;
        }
        distance -= remaining;
        row = Row {
            item: row.item + 1,
            offset: 0,
        };
    }
    row
}

fn reveal<Card>(list: &mut List<Card>, item: usize, top: Row, page: usize) -> Row
where
    Card: FnMut(usize) -> Vec<Line<'static>>,
{
    if item <= top.item {
        return Row { item, offset: 0 };
    }
    let end = Row {
        item: item + 1,
        offset: 0,
    };
    let lowest = raise(list, end, page);
    if (lowest.item, lowest.offset) > (top.item, top.offset) {
        lowest
    } else {
        top
    }
}

fn position<Card>(
    list: &mut List<Card>,
    start: Start,
    (up, down): (usize, usize),
    page: usize,
) -> Row
where
    Card: FnMut(usize) -> Vec<Line<'static>>,
{
    let end = Row {
        item: list.count,
        offset: 0,
    };
    let limit = raise(list, end, page);
    let origin = match start {
        Start::Bottom => limit,
        Start::Reveal { item, top } => reveal(list, item, top, page),
        Start::Row(row) => lower(list, row, 0),
    };
    let raised = raise(list, origin, up);
    let moved = lower(list, raised, down);
    if (moved.item, moved.offset) < (limit.item, limit.offset) {
        moved
    } else {
        limit
    }
}

fn visible(area: Rect, start: usize, count: usize, top: usize) -> Option<Rect> {
    let page = usize::from(area.height);
    let first = start.max(top);
    let last = (start + count).min(top + page);
    if first >= last {
        return None;
    }
    let (Ok(y), Ok(height)) = (u16::try_from(first - top), u16::try_from(last - first)) else {
        return None;
    };
    let rect = Rect::new(area.x, area.y + y, area.width, height);
    Some(rect)
}

pub fn block(
    frame: &mut ratatui::Frame<'_>,
    area: Rect,
    (start, count, block): (usize, usize, Block<'_>),
    top: usize,
) {
    if let Some(rect) = visible(area, start, count, top) {
        frame.render_widget(block, rect);
    }
}

pub fn stack(
    frame: &mut ratatui::Frame<'_>,
    area: Rect,
    blocks: Vec<(usize, usize, Paragraph<'_>)>,
    top: usize,
) {
    for (start, count, block) in blocks {
        let Some(rect) = visible(area, start, count, top) else {
            continue;
        };
        let offset = top.saturating_sub(start);
        match u16::try_from(offset) {
            Ok(value) => {
                let visible = block.scroll((value, 0));
                frame.render_widget(visible, rect);
            }
            Err(error) => {
                let notice = format!("Message exceeds terminal scroll limit: {error}");
                let warning = Paragraph::new(notice);
                frame.render_widget(warning, rect);
            }
        }
    }
}

pub fn overlay<Card>(
    frame: &mut ratatui::Frame<'_>,
    panel: &Panel<'_>,
    count: usize,
    (start, moves): (Start, (usize, usize)),
    card: Card,
) -> Option<Row>
where
    Card: FnMut(usize) -> Vec<Line<'static>>,
{
    let mut values = panel.spacing.split_whitespace().map(str::parse::<u16>);
    let (Some(Ok(horizontal)), Some(Ok(vertical))) = (values.next(), values.next()) else {
        return None;
    };
    let margin = Margin {
        horizontal,
        vertical,
    };
    let canvas = frame.area();
    let area = canvas.inner(margin);
    let border = Block::bordered()
        .title(panel.title)
        .title_bottom(panel.help);
    let inner = border.inner(area);
    frame.render_widget(Clear, canvas);
    frame.render_widget(border, area);
    let page = usize::from(inner.height);
    let mut list = List {
        card,
        cards: BTreeMap::new(),
        count,
        width: inner.width,
    };
    let row = position(&mut list, start, moves, page);
    let mut blocks = Vec::new();
    let mut total = 0;
    for item in row.item..count {
        if total >= row.offset + page {
            break;
        }
        measured(&mut list, item);
        if let Some((body, height)) = list.cards.remove(&item) {
            blocks.push((total, height, body));
            total += height;
        }
    }
    stack(frame, inner, blocks, row.offset);
    Some(row)
}

pub fn take_columns(mut text: String, mut columns: usize) -> String {
    use unicode_segmentation::UnicodeSegmentation as _;
    use unicode_width::UnicodeWidthStr as _;

    let end = text.grapheme_indices(true).find_map(|(offset, cluster)| {
        let width = cluster.width();
        if width > columns {
            return Some(offset);
        }
        columns -= width;
        None
    });
    if let Some(offset) = end {
        text.truncate(offset);
    }
    text
}

pub fn register(engine: &mut Engine) {
    engine.register_fn("ui-width", |text: String| {
        let source = text.as_str();
        unicode_width::UnicodeWidthStr::width(source)
    });
    engine.register_fn("ui-take-columns", take_columns);
    engine.register_fn("ui-trim", |text: String| text.trim().to_owned());
    engine.register_fn("ui-split", |source: String, delimiter: String| {
        let pieces = source.split(&delimiter).map(string);
        list(pieces)
    });
    engine.register_fn("ui-prefix", |source: String, prefix: String| {
        source.starts_with(&prefix)
    });
    engine.register_fn("ui-json", |source: String| {
        match serde_json::from_str::<Value>(&source) {
            Ok(value) => data(&value),
            Err(error) => {
                tracing::debug!(%error);
                SteelVal::BoolV(false)
            }
        }
    });
}

pub fn roles(value: &str) -> Result<Vec<Role>, Error> {
    value.split_whitespace().map(role).collect()
}

pub fn role(name: &str) -> Result<Role, Error> {
    ROLES
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, role)| *role)
        .ok_or_else(|| {
            let missing = name.to_owned();
            Error::Action(missing)
        })
}

fn style(role: Role, colors: &Palette) -> Style {
    let base = Style::default();
    match role {
        Role::Accent => base.fg(colors.accent),
        Role::Bold => base.bold(),
        Role::Code => base.bg(colors.code),
        Role::Error => base.fg(colors.number).bold(),
        Role::Italic => base.italic(),
        Role::Muted => base.fg(colors.muted),
        Role::Number => base.fg(colors.number),
        Role::Panel => base.bg(colors.panel),
        Role::Strike => base.crossed_out(),
        Role::String => base.fg(colors.string),
        Role::Text => base.fg(colors.text),
        Role::Underline => base.underlined(),
        Role::Warning => base.fg(colors.warning),
    }
}

pub fn combined(roles: &[Role], colors: &Palette) -> Style {
    let base = Style::default();
    roles.iter().fold(base, |combined, role| {
        let addition = style(*role, colors);
        combined.patch(addition)
    })
}

fn text(value: &SteelVal) -> Result<&str, Error> {
    let SteelVal::StringV(value) = value else {
        return Err(Error::Shape);
    };
    let result = value.as_str();
    Ok(result)
}

fn owned(line: Line<'_>) -> Line<'static> {
    let mut output = Line::default();
    for span in line.spans {
        let token = span.content.into_owned();
        let styled = Span::styled(token, span.style);
        output.push_span(styled);
    }
    output.style = line.style;
    output
}

fn append(target: &mut Line<'static>, line: Line<'static>) {
    for mut span in line.spans {
        span.style = line.style.patch(span.style);
        target.push_span(span);
    }
}

fn grid_rows(
    destinations: &mut Destinations,
    rows: &SteelVal,
    colors: &Palette,
    width: usize,
) -> Result<Vec<Vec<Line<'static>>>, Error> {
    let SteelVal::ListV(rows) = rows else {
        return Err(Error::Shape);
    };
    let mut grid = Vec::new();
    for row in rows.iter() {
        let SteelVal::ListV(cells) = row else {
            return Err(Error::Shape);
        };
        let mut columns = Vec::new();
        for cell in cells.iter() {
            let pieces = draw(destinations, cell, colors, width)?;
            columns.extend(pieces);
        }
        grid.push(columns);
    }
    Ok(grid)
}

pub fn document(value: &SteelVal, colors: &Palette, width: usize) -> Result<Document, Error> {
    let mut destinations = Destinations::new();
    let lines = draw(&mut destinations, value, colors, width)?;
    Ok(Document {
        destinations,
        lines,
    })
}

fn hyperlink(
    destinations: &mut Destinations,
    url: &str,
    lines: &mut [Line<'_>],
) -> Result<(), Error> {
    if web(url)
        && !url.contains(char::is_control)
        && !url.contains(char::is_whitespace)
        && let Ok(parsed) = reqwest::Url::parse(url)
    {
        let count = destinations.len();
        let index = u16::try_from(count)?;
        let code = u32::from(index);
        let marker = ratatui::style::Color::from_u32(code);
        let destination = parsed.into();
        destinations.insert(marker, destination);
        for line in lines {
            line.style.underline_color = Some(marker);
        }
    }
    Ok(())
}

fn draw(
    destinations: &mut Destinations,
    value: &SteelVal,
    colors: &Palette,
    width: usize,
) -> Result<Vec<Line<'static>>, Error> {
    if let SteelVal::StringV(content) = value {
        let rows = content
            .as_str()
            .split('\n')
            .map(|row| {
                let copy = row.to_owned();
                Line::from(copy)
            })
            .collect();
        return Ok(rows);
    }
    let SteelVal::ListV(node) = value else {
        return Err(Error::Shape);
    };
    let mut parts = node.iter();
    let head = parts.next().ok_or(Error::Shape)?;
    let action = text(head)?;
    let args = parts.collect::<Vec<_>>();
    let mut lines = Vec::new();
    match (action, args.as_slice()) {
        ("column", children) => {
            for child in children {
                let block = draw(destinations, child, colors, width)?;
                lines.extend(block);
            }
        }
        ("row", children) => {
            let mut line = Line::default();
            for child in children {
                let mut block = draw(destinations, child, colors, width)?;
                if block.len() != 1 {
                    return Err(Error::Shape);
                }
                let piece = block.pop().ok_or(Error::Shape)?;
                append(&mut line, piece);
            }
            lines.push(line);
        }
        ("hyperlink", [target, child]) => {
            let url = text(target)?;
            lines = draw(destinations, child, colors, width)?;
            hyperlink(destinations, url, &mut lines)?;
        }
        ("target" | "style", [name, child]) => {
            let name = text(name)?;
            lines = draw(destinations, child, colors, width)?;
            let decoration = if action == "target" {
                let Some(style) = crate::theme::named(colors, name) else {
                    let message = format!("Unknown theme target: {name}");
                    return Ok(vec![Line::from(message)]);
                };
                style
            } else {
                let role = role(name)?;
                style(role, colors)
            };
            for line in &mut lines {
                line.style = line.style.patch(decoration);
            }
        }
        ("divider", [symbol]) => {
            let glyph = text(symbol)?;
            if unicode_width::UnicodeWidthStr::width(glyph) != 1 {
                return Err(Error::Shape);
            }
            let rule = glyph.repeat(width);
            let line = Line::from(rule);
            lines.push(line);
        }
        ("fill", [child]) => {
            let rows = draw(destinations, child, colors, width)?;
            for line in rows {
                highlight::fill(&mut lines, line, width);
            }
        }
        ("grid", [SteelVal::IntV(minimum), bar, rule, cross, end, rows]) => {
            let grid = grid_rows(destinations, rows, colors, width)?;
            let markers = [text(bar)?, text(rule)?, text(cross)?, text(end)?];
            let minimum = usize::try_from(*minimum)?;
            lines = highlight::table(grid, colors, width, minimum, markers);
        }
        ("highlight", [name, source]) => {
            let language = text(name)?;
            let code = text(source)?;
            for row in code.split('\n') {
                let highlighted = highlight::syntax(row, language, colors);
                let line = owned(highlighted);
                lines.push(line);
            }
        }
        _ => {
            let name = action.to_owned();
            let error = Error::Action(name);
            return Err(error);
        }
    }
    Ok(lines)
}

fn contains_fit(node: &chat::Node) -> bool {
    match node {
        chat::Node::Fit { .. } => true,
        chat::Node::Row(children) | chat::Node::Column(children) => {
            children.iter().any(contains_fit)
        }
        chat::Node::Target { child, .. }
        | chat::Node::Style { child, .. }
        | chat::Node::Hyperlink { child, .. }
        | chat::Node::Fill(child) => contains_fit(child),
        chat::Node::Empty
        | chat::Node::Text(_)
        | chat::Node::Highlight { .. }
        | chat::Node::Grid { .. } => false,
    }
}

fn fit_line(line: Line<'static>, columns: usize, marker: &str) -> Line<'static> {
    use unicode_width::UnicodeWidthStr as _;
    if columns == 0 {
        return Line::default();
    }
    if line.width() <= columns {
        return line;
    }
    let text_marker = marker.to_owned();
    let suffix = take_columns(text_marker, columns);
    let suffix_width = suffix.width();
    let mut remaining = columns.saturating_sub(suffix_width);
    let mut spans = Vec::new();
    let mut last_style = line.style;
    for span in line.spans {
        let span_style = line.style.patch(span.style);
        last_style = span_style;
        let width = span.content.as_ref().width();
        if width <= remaining {
            remaining -= width;
            let styled = Span::styled(span.content, span_style);
            spans.push(styled);
        } else {
            if remaining > 0 {
                let raw = span.content.into_owned();
                let truncated = take_columns(raw, remaining);
                let styled = Span::styled(truncated, span_style);
                spans.push(styled);
            }
            break;
        }
    }
    let ellipsis = Span::styled(suffix, last_style);
    spans.push(ellipsis);
    Line::from(spans)
}

fn draw_row(
    destinations: &mut Destinations,
    children: &[chat::Node],
    colors: &Palette,
    width: usize,
    fit_budget: Option<usize>,
) -> Result<Line<'static>, Error> {
    let has_fit = children.iter().any(contains_fit);
    if !has_fit {
        let mut line = Line::default();
        for child in children {
            let block = draw_node(destinations, child, colors, width, fit_budget)?;
            if block.is_empty() {
                continue;
            }
            if block.len() != 1 {
                return Err(Error::Shape);
            }
            if let Some(piece) = block.into_iter().next() {
                append(&mut line, piece);
            }
        }
        return Ok(line);
    }
    let mut rendered: Vec<Option<Line<'static>>> = vec![None; children.len()];
    let mut fixed_width = 0_usize;
    for (index, child) in children.iter().enumerate() {
        if contains_fit(child) {
            continue;
        }
        let block = draw_node(destinations, child, colors, width, None)?;
        if block.is_empty() {
            continue;
        }
        if block.len() != 1 {
            return Err(Error::Shape);
        }
        if let Some(piece) = block.into_iter().next() {
            fixed_width += piece.width();
            if let Some(slot) = rendered.get_mut(index) {
                *slot = Some(piece);
            }
        }
    }
    let budget = match fit_budget {
        Some(limit) => limit,
        None => width,
    };
    let available = budget.saturating_sub(fixed_width);
    for (index, child) in children.iter().enumerate() {
        if !contains_fit(child) {
            continue;
        }
        let limit = Some(available);
        let block = draw_node(destinations, child, colors, width, limit)?;
        if block.is_empty() {
            continue;
        }
        if block.len() != 1 {
            return Err(Error::Shape);
        }
        if let Some(slot) = rendered.get_mut(index) {
            *slot = block.into_iter().next();
        }
    }
    let mut line = Line::default();
    for piece in rendered.into_iter().flatten() {
        append(&mut line, piece);
    }
    Ok(line)
}

fn draw_node(
    destinations: &mut Destinations,
    node: &chat::Node,
    colors: &Palette,
    width: usize,
    fit_budget: Option<usize>,
) -> Result<Vec<Line<'static>>, Error> {
    match node {
        chat::Node::Empty => Ok(vec![]),
        chat::Node::Text(content) => {
            let lines = content
                .split('\n')
                .map(|row| {
                    let owned_row = row.to_owned();
                    Line::from(owned_row)
                })
                .collect();
            Ok(lines)
        }
        chat::Node::Column(children) => {
            let mut lines = Vec::new();
            for child in children {
                let block = draw_node(destinations, child, colors, width, fit_budget)?;
                lines.extend(block);
            }
            Ok(lines)
        }
        chat::Node::Row(children) => {
            let line = draw_row(destinations, children, colors, width, fit_budget)?;
            Ok(vec![line])
        }
        chat::Node::Hyperlink { url, child } => {
            let mut lines = draw_node(destinations, child, colors, width, fit_budget)?;
            hyperlink(destinations, url, &mut lines)?;
            Ok(lines)
        }
        chat::Node::Target { name, child } => {
            let mut lines = draw_node(destinations, child, colors, width, fit_budget)?;
            let Some(decoration) = crate::theme::named(colors, name) else {
                let message = format!("Unknown theme target: {name}");
                return Ok(vec![Line::from(message)]);
            };
            for line in &mut lines {
                line.style = line.style.patch(decoration);
            }
            Ok(lines)
        }
        chat::Node::Style { role: name, child } => {
            let mut lines = draw_node(destinations, child, colors, width, fit_budget)?;
            let parsed_role = role(name)?;
            let decoration = style(parsed_role, colors);
            for line in &mut lines {
                line.style = line.style.patch(decoration);
            }
            Ok(lines)
        }
        chat::Node::Highlight { language, code } => {
            let mut lines = Vec::new();
            for row in code.split('\n') {
                let highlighted = highlight::syntax(row, language, colors);
                let line = owned(highlighted);
                lines.push(line);
            }
            Ok(lines)
        }
        chat::Node::Fill(child) => {
            let rows = draw_node(destinations, child, colors, width, fit_budget)?;
            let mut lines = Vec::new();
            for line in rows {
                highlight::fill(&mut lines, line, width);
            }
            Ok(lines)
        }
        chat::Node::Fit { marker, child } => {
            let mut rows = draw_node(destinations, child, colors, width, fit_budget)?;
            let limit = match fit_budget {
                Some(budget) => budget,
                None => width,
            };
            for line in &mut rows {
                let owned_line = std::mem::take(line);
                *line = fit_line(owned_line, limit, marker);
            }
            Ok(rows)
        }
        chat::Node::Grid {
            minimum,
            bar,
            rule,
            cross,
            end,
            rows,
        } => {
            let mut grid = Vec::new();
            for row in rows {
                let mut columns = Vec::new();
                for cell in row {
                    let pieces = draw_node(destinations, cell, colors, width, None)?;
                    columns.extend(pieces);
                }
                grid.push(columns);
            }
            let markers = [bar.as_str(), rule.as_str(), cross.as_str(), end.as_str()];
            let table = highlight::table(grid, colors, width, *minimum, markers);
            Ok(table)
        }
    }
}

pub fn node(node: &chat::Node, colors: &Palette, width: usize) -> Result<Document, Error> {
    let mut destinations = Destinations::new();
    let lines = draw_node(&mut destinations, node, colors, width, None)?;
    Ok(Document {
        destinations,
        lines,
    })
}

pub fn nodes(
    nodes: &[chat::Node],
    colors: &Palette,
    width: usize,
) -> Result<Vec<Line<'static>>, Error> {
    let mut destinations = Destinations::new();
    let mut lines = Vec::new();
    for node in nodes {
        let block = draw_node(&mut destinations, node, colors, width, None)?;
        lines.extend(block);
    }
    Ok(lines)
}

pub fn rows(frame: &mut ratatui::Frame<'_>, rows: Vec<Line<'_>>) {
    let area = frame.area();
    let widget = Paragraph::new(rows);
    frame.render_widget(widget, area);
}
