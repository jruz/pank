use crate::{
    capabilities::blocks,
    config, extensions, live,
    modules::{self, Extension},
    theme,
};
use pank_gleam::{
    Session,
    contracts::{interface, layout, panel, theme as palette},
};
use std::{io, path::Path};
pub type Panel = live::View<panel::Snapshot, Option<panel::Rows>>;
pub type Layout = live::View<layout::Viewport, Option<layout::Layout>>;
pub type Theme = live::View<(), Option<palette::Theme>>;
pub type Interface = live::View<interface::Prompt, Option<interface::Interface>>;

pub fn source(root: &Path, extension: Extension) -> live::Source {
    let name = modules::file(extension);
    let bundled = modules::source(extension);
    match config::gleam(name) {
        Some(path) => {
            let file = path.to_owned();
            live::Source::Selected(file)
        }
        None if config::discover() => {
            let file = root.join(name);
            live::Source::Discovered(file, bundled)
        }
        None => live::Source::Bundled(bundled),
    }
}
fn missing(error: Option<String>) -> io::Error {
    match error {
        Some(reason) => io::Error::other(reason),
        None => io::Error::other("Missing view reply"),
    }
}
pub async fn layout(session: &Session, root: &Path) -> io::Result<Layout> {
    let source = source(root, Extension::Layout);
    let mut view = live::start(session, source, &layout::VIEW)?;
    live::update(&view, layout::Viewport::Initial);
    live::changed(&mut view).await?;
    Ok(view)
}
pub fn spec(view: &Layout) -> io::Result<layout::Layout> {
    live::value(view).ok_or_else(|| {
        let reason = live::error(view, "Layout");
        missing(reason)
    })
}

pub fn prepare(spec: layout::Layout) -> extensions::Layout {
    let spacing = theme::Spacing {
        conversation: spec.conversation.into(),
        input: spec.input.into(),
        margin: spec.margin.into(),
    };
    let blocks = spec.blocks.into_iter().map(blocks::prepare).collect();
    extensions::Layout { blocks, spacing }
}
pub async fn theme(session: &Session, root: &Path) -> io::Result<(Theme, theme::Palette)> {
    let source = source(root, Extension::Theme);
    let mut view = live::start(session, source, &palette::VIEW)?;
    live::update(&view, ());
    live::changed(&mut view).await?;
    let colors = colors(&view)?;
    Ok((view, colors))
}
pub fn colors(view: &Theme) -> io::Result<theme::Palette> {
    let value = live::value(view).ok_or_else(|| {
        let reason = live::error(view, "Theme");
        missing(reason)
    })?;
    theme::parse(&value).map_err(io::Error::other)
}

pub async fn interface(
    session: &Session,
    root: &Path,
    input: interface::Prompt,
) -> io::Result<(Interface, interface::Interface)> {
    let source = source(root, Extension::Interface);
    let mut view = live::start(session, source, &interface::VIEW)?;

    live::update(&view, input);
    live::changed(&mut view).await?;
    let labels = labels(&view)?;
    Ok((view, labels))
}
pub fn labels(view: &Interface) -> io::Result<interface::Interface> {
    let data = live::value(view).ok_or_else(|| {
        let reason = live::error(view, "Interface");
        missing(reason)
    })?;
    data.border
        .parse::<ratatui::widgets::BorderType>()
        .map_err(io::Error::other)?;
    data.error_color
        .parse::<ratatui::style::Color>()
        .map_err(io::Error::other)?;
    crate::selection::style(&data.selection_style).map_err(io::Error::other)?;
    for role in &data.pending {
        crate::capabilities::render::role(role).map_err(io::Error::other)?;
    }
    Ok(data)
}
pub fn panel(session: &Session, root: &Path, name: &str) -> io::Result<Panel> {
    let file = format!("{name}.gleam");
    let path = match config::gleam(&file) {
        Some(path) => path.to_owned(),
        None if config::discover() => root.join(&file),
        None => {
            let reason = format!("Select {file} with --extension");
            let error = io::Error::other(reason);
            return Err(error);
        }
    };
    let legacy = path.with_extension("scm");
    if !path.try_exists()? && legacy.try_exists()? {
        let reason = format!("Replace {name}.scm with {file}");
        let error = io::Error::other(reason);
        return Err(error);
    }
    let source = live::Source::Selected(path);
    live::start(session, source, &panel::VIEW)
}
pub fn rows(view: &Panel, colors: &theme::Palette) -> Vec<ratatui::text::Line<'static>> {
    live::value(view)
        .into_iter()
        .flatten()
        .map(|row| {
            let spans = row
                .into_iter()
                .map(|span| {
                    let style = span
                        .target
                        .as_deref()
                        .and_then(|name| theme::named(colors, name));
                    match style {
                        Some(style) => ratatui::text::Span::styled(span.text, style),
                        None => ratatui::text::Span::raw(span.text),
                    }
                })
                .collect::<Vec<_>>();
            ratatui::text::Line::from(spans)
        })
        .collect()
}
pub async fn changed_blocks(renderers: &mut [(String, Panel)]) -> io::Result<()> {
    use futures_util::StreamExt as _;
    let changes = renderers.iter_mut().map(|(_, view)| live::changed(view));
    let mut pending = futures_util::stream::FuturesUnordered::from_iter(changes);
    match pending.next().await {
        Some(result) => result,
        None => std::future::pending().await,
    }
}
