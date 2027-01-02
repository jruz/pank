use crate::{
    capabilities::{appearance::source, render},
    editor, extensions, live,
    modules::Extension,
    provider, theme, transcript, ui,
};

use pank_gleam::{
    self as gleam,
    contracts::{
        commands::{self, ResolvedTarget},
        editor as bindings, input,
    },
};
use ratatui::text::{Line, Span};
use std::{io, path, sync::Arc};

pub type Prompt = live::View<input::Facts, Arc<input::View>>;
pub type Keys = live::View<(), Arc<bindings::Bindings>>;
pub type Mouse = live::View<(), Option<Arc<bindings::Mouse>>>;

pub enum Choice {
    Invoke(commands::Invocation),
    Shortcut(editor::Shortcut),
}

pub async fn bindings_changed(keys: &mut Keys, mouse: &mut Mouse) -> io::Result<()> {
    tokio::select! {
        result = live::changed(keys) => result,
        result = live::changed(mouse) => result,
    }
}

pub async fn start(
    directory: &path::Path,
    session: &gleam::Session,
) -> io::Result<(Keys, Mouse, Prompt)> {
    let key_source = source(directory, Extension::Keybindings);
    let mouse_source = source(directory, Extension::Mouse);
    let input_source = source(directory, Extension::Input);
    let mut keys = live::start(session, key_source, &bindings::KEYS)?;
    let mut mouse = live::start(session, mouse_source, &bindings::MOUSE)?;
    let prompt = live::start(session, input_source, &input::VIEW)?;

    live::update(&keys, ());
    live::update(&mouse, ());
    tokio::try_join!(live::changed(&mut keys), live::changed(&mut mouse),)?;
    if let Some(error) = live::error(&keys, "Keybindings") {
        let error = io::Error::other(error);
        return Err(error);
    }
    Ok((keys, mouse, prompt))
}

fn presets(settings: &extensions::Settings) -> Vec<input::Preset> {
    extensions::presets(settings)
        .iter()
        .map(|preset| input::Preset {
            provider: preset.name.clone(),
            model: preset.model.clone(),
            effort: provider::thinking_text(&preset.effort).to_owned(),
            default_effort: preset.effort_source.as_deref() == Some("default"),
        })
        .collect()
}

fn published_commands(registry: Option<&commands::Registry>) -> Vec<input::Command> {
    let Some(registry) = registry else {
        return Vec::new();
    };
    commands::entries(registry)
        .iter()
        .map(|entry| {
            let id = commands::entry_id(entry);
            let name = commands::entry_name(entry);
            input::Command {
                id: commands::id_str(id).to_owned(),
                name: commands::slash_str(name).to_owned(),
                title: commands::entry_title(entry).to_owned(),
                shortcut: commands::entry_shortcut(entry).to_owned(),
                help: commands::entry_help(entry).to_owned(),
            }
        })
        .collect()
}

#[must_use]
pub fn facts(
    model: &ui::Model,
    settings: &extensions::Settings,
    registry: Option<&commands::Registry>,
    menu: input::Menu,
    panel: input::Panel,
    colors: &theme::Palette,
) -> input::Facts {
    let frame = if model.spinner_enabled {
        model.spinner.to_string()
    } else {
        String::new()
    };
    let messages = match transcript::unseen(&model.transcript, &model.transcript.scroll) {
        Some(n) => n.to_string(),
        None => String::new(),
    };

    input::Facts {
        commands: published_commands(registry),
        presets: presets(settings),
        phase: ui::phase(model).to_owned(),
        frame,
        messages,
        reading: model.transcript.scroll.reading,
        menu,
        panel,
        targets: colors.targets.keys().cloned().collect(),
        roles: render::ROLES
            .iter()
            .map(|(name, _)| (*name).to_owned())
            .collect(),
    }
}

#[must_use]
pub fn choose(
    view: &input::View,
    palette: &editor::Palette,
    settings: &extensions::Settings,
    registry: Option<&commands::Registry>,
) -> Option<Choice> {
    let selection = view.selection.as_ref()?;
    if selection.query != editor::draft(&palette.query) || selection.offset != palette.offset {
        return None;
    }
    match &selection.action {
        input::Action::Command(id) => {
            let registry = registry?;
            let Ok(invocation) = commands::invoke_id(registry, id, "") else {
                return None;
            };
            let choice = match commands::invocation_target(&invocation) {
                ResolvedTarget::Palette => {
                    let shortcut = editor::Shortcut::Palette { consume: false };
                    Choice::Shortcut(shortcut)
                }
                ResolvedTarget::Editor(binding) => {
                    let shortcut = editor::Shortcut::Key {
                        binding: *binding,
                        behavior: editor::KeyBehavior::Edit,
                    };
                    Choice::Shortcut(shortcut)
                }
                ResolvedTarget::Model(name) => {
                    let selected_name = name.clone();
                    let action = editor::SelectionAction::Named(selected_name);
                    let shortcut = editor::Shortcut::SelectModel {
                        action,
                        consume: false,
                    };
                    Choice::Shortcut(shortcut)
                }
                ResolvedTarget::ApiKeys
                | ResolvedTarget::Cache
                | ResolvedTarget::Context
                | ResolvedTarget::Continue
                | ResolvedTarget::Extension
                | ResolvedTarget::Help
                | ResolvedTarget::Instructions
                | ResolvedTarget::Jobs
                | ResolvedTarget::New
                | ResolvedTarget::PeerNotice
                | ResolvedTarget::Notice
                | ResolvedTarget::Reload
                | ResolvedTarget::Sessions
                | ResolvedTarget::Subagents
                | ResolvedTarget::Usage => Choice::Invoke(invocation),
            };
            Some(choice)
        }
        input::Action::Shortcut(shortcut) => {
            if let editor::Shortcut::SelectModel {
                action: editor::SelectionAction::Choose(slot),
                ..
            } = shortcut
                && view.presets.get(*slot) != presets(settings).get(*slot)
            {
                return None;
            }
            let cloned = shortcut.clone();
            let choice = Choice::Shortcut(cloned);
            Some(choice)
        }
    }
}

#[must_use]
pub fn palette(palette: &editor::Palette) -> input::Menu {
    let query = editor::draft(&palette.query).to_owned();
    input::Menu::Palette(query, palette.offset)
}

pub fn line(row: &[input::Span], colors: &theme::Palette) -> io::Result<Line<'static>> {
    let mut line = Line::default();
    for span in row {
        let style = if let Some(style) = theme::named(colors, &span.style) {
            style
        } else {
            let roles = render::roles(&span.style).map_err(io::Error::other)?;
            render::combined(&roles, colors)
        };
        let content = span.text.clone();
        let piece = Span::styled(content, style);
        line.push_span(piece);
    }
    Ok(line)
}
pub fn rows(data: &input::Rows, colors: &theme::Palette) -> io::Result<Vec<Line<'static>>> {
    data.iter().map(|row| line(row, colors)).collect()
}
pub fn scroll(view: &input::View, colors: &theme::Palette, room: u16) -> io::Result<Line<'static>> {
    let spans = std::slice::from_ref(&view.scroll);
    let mut label = line(spans, colors)?;
    if label.width() + view.hint.chars().count() <= usize::from(room)
        && let Some(span) = label.spans.first_mut()
    {
        span.content.to_mut().push_str(&view.hint);
    }
    Ok(label)
}

pub fn input_dialog(
    frame: &mut ratatui::Frame<'_>,
    view: &input::Dialog,
    colors: &theme::Palette,
    state: crate::capabilities::popup::State,
    searchable: bool,
) -> Option<ratatui::layout::Rect> {
    let panel = render::Panel {
        fill_height: false,
        state,
        searchable,
        modal: &view.modal,
        colors,
    };
    let top = render::Row { item: 0, offset: 0 };

    let start = match view.focus {
        Some(item) => render::Start::Reveal { item, top },
        None => render::Start::Row(top),
    };
    let count = view.cards.len();
    let position = render::overlay(frame, &panel, count, (start, (0, 0)), |index| {
        let Some(card) = view.cards.get(index) else {
            return Vec::new();
        };
        match rows(card, colors) {
            Ok(lines) => lines,
            Err(error) => vec![Line::from(error.to_string())],
        }
    });
    position.map(|(_, bounds)| bounds.outer)
}
