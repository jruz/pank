use crate::{
    capabilities::popup, editor::Binding, job_view, modal, picker, turns, ui, ui_control::Action,
};

fn inspect(model: &ui::Model, jobs: Option<&job_view::Viewer>) -> String {
    let history = &model.transcript.tools;
    let (name, state, extra) = if let Some(view) = jobs {
        let (name, state, index) = job_view::position(view);
        (name, state, serde_json::json!({"index":index}))
    } else if let Some(palette) = &model.palette {
        (
            "palette",
            palette.popup,
            serde_json::json!({"offset":palette.offset}),
        )
    } else if history.help.is_some() {
        ("help", history.popup, serde_json::json!({}))
    } else if let Some(selector) = &history.selector {
        let index = match &selector.choices {
            modal::Choices::Sessions(list) => picker::cursor(list),
            modal::Choices::Turns(list) => turns::cursor(list),
        };
        (
            modal::mode(history),
            history.popup,
            serde_json::json!({"index":index}),
        )
    } else if modal::open(history) {
        let (page, expanded) = if modal::shows_workers(history) {
            ("subagents", history.worker_expanded)
        } else {
            ("main", history.expanded)
        };
        (
            "tools",
            history.popup,
            serde_json::json!({"page":page,"expanded":expanded}),
        )
    } else {
        return serde_json::json!({"modal":null}).to_string();
    };
    let fullscreen = matches!(
        popup::size(state, popup::Size::Standard),
        popup::Size::Screen
    );
    let focus = if matches!(name, "palette" | "sessions") && !popup::list(state) {
        "search"
    } else {
        "list"
    };
    serde_json::json!({"modal":name,"fullscreen":fullscreen,"focus":focus,"state":extra})
        .to_string()
}

fn navigate(model: &mut ui::Model, jobs: Option<&mut job_view::Viewer>, binding: Binding) -> bool {
    let tools = &mut model.transcript.tools;
    let mode = if jobs.is_some() {
        "jobs"
    } else if model.palette.is_some() {
        "palette"
    } else {
        modal::mode(tools)
    };
    let tabs = matches!(
        binding,
        Binding::Compact | Binding::Full | Binding::ToggleOutput
    );
    let jump = matches!(
        binding,
        Binding::PageUp | Binding::PageDown | Binding::Top | Binding::Bottom
    );
    if tabs && !matches!(mode, "compact" | "full")
        || binding == Binding::ToggleFocus && !matches!(mode, "palette" | "sessions")
        || jump && mode == "palette"
    {
        return false;
    }
    if let Some(view) = jobs {
        return job_view::navigate(view, binding);
    }
    if model.palette.is_some() {
        ui::filter_palette(model, binding, "");
        return true;
    }
    modal::handle(tools, binding)
}

fn close(model: &mut ui::Model, jobs: &mut Option<job_view::Viewer>) {
    if let Some(view) = jobs {
        if job_view::back(view) {
            *jobs = None;
        }
    } else if model.palette.is_some() {
        ui::filter_palette(model, Binding::Back, "");
    } else {
        let history = &mut model.transcript.tools;
        let binding = if history.help.is_some() {
            Binding::Back
        } else {
            Binding::Chat
        };
        modal::handle(history, binding);
    }
}

pub fn apply(
    model: &mut ui::Model,
    jobs: &mut Option<job_view::Viewer>,
    action: Action,
    resume: &str,
) -> Result<String, String> {
    let open = jobs.is_some() || model.palette.is_some() || modal::open(&model.transcript.tools);
    match action {
        Action::Inspect => {}
        Action::Close if open => close(model, jobs),
        Action::Navigate(binding) if open => {
            let viewer = jobs.as_mut();
            if !navigate(model, viewer, binding) {
                let reason = "Unsupported action for this modal".to_owned();
                return Err(reason);
            }
        }
        Action::Close | Action::Navigate(_) => {
            let reason = "No modal is open".to_owned();
            return Err(reason);
        }
        _ if open => {
            let reason = "Close the current modal first".to_owned();
            return Err(reason);
        }
        Action::Jobs(view) => *jobs = Some(*view),
        Action::Palette => {
            let palette = crate::editor::Palette::default();
            model.palette = Some(palette);
        }
        Action::Help => {
            modal::handle(&mut model.transcript.tools, Binding::Help);
        }
        Action::Tools => {
            modal::handle(&mut model.transcript.tools, Binding::Compact);
        }
        Action::Context(mut rows) => {
            rows.reopened = model.history == ui::History::Reopened;
            let event = ui::Message::ContextOpened(rows);
            ui::update(model, event);
        }
        Action::Sessions(entries) => {
            let command = resume.to_owned();
            let opened = ui::Message::SessionsOpened(picker::Intent::Resume, command);
            ui::update(model, opened);
            let listing = Ok(entries);
            let ready = ui::Message::SessionsListed(listing);
            ui::update(model, ready);
        }
    }
    let viewer = jobs.as_ref();
    let state = inspect(model, viewer);
    Ok(state)
}
