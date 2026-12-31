pub use super::listener::listener_previews;
use super::{
    Feature, Request, cache, chat, commands, context, input, interface, layout, panel, status,
    theme, tools,
};
pub use crate::adapters::catalog::{Catalog, Preview};
use crate::{
    adapters::{catalog::Surface, scenario::render},
    primitives::{Error, Module},
    protocol::Call,
};

pub async fn validate<I, O>(feature: &mut Feature<I, O>, data: I) -> Result<Catalog, Error> {
    let surface = match (feature.contract.request)(data) {
        Request::Cache(_) => Surface::Cache,
        Request::Chat(chat) => match *chat {
            chat::Input::Activity(_) => Surface::Activity,
            chat::Input::Conversation(_) => Surface::Conversation,
            chat::Input::Messages(_) => Surface::Messages,
            chat::Input::Tools(_) => Surface::Tools,
        },
        Request::Context(data) if matches!(*data, context::Input::View(_)) => Surface::Context,
        Request::Commands(data) if matches!(*data, commands::Request::Help) => Surface::Help,
        Request::Input(mut facts) => {
            facts.menu = input::Menu::Hidden;
            facts.panel = input::Panel::Closed;
            facts.commands.clear();
            facts.presets.clear();
            Surface::Input(facts)
        }
        Request::Interface(_) => Surface::Interface,
        Request::Layout(_) => Surface::Layout,
        Request::Panel(_) => Surface::Panel,
        Request::Status(_) => Surface::Status,
        Request::Theme => Surface::Theme,
        _ => {
            let empty = Catalog::new();
            return Ok(empty);
        }
    };
    let request = Request::Scenarios(surface);
    let call = Call::Request(request);
    crate::runtime::invoke(&mut feature.program, call, 0).await
}

pub fn bundled() -> Result<Catalog, String> {
    let mut all = Catalog::new();
    let mut add = |owner: &str,
                   modules: fn(&str) -> Vec<Module>,
                   source: &str,
                   surface: Surface|
     -> Result<(), String> {
        let modules = modules(source);
        let program = crate::compiler::standalone(&modules)?;
        let catalog = render(&program, &modules, &surface)?;
        let previews = catalog
            .into_iter()
            .map(|(name, view)| (format!("{owner}.{name}"), view));
        all.extend(previews);
        Ok(())
    };
    let facts = input::Facts {
        commands: vec![],
        presets: vec![],
        phase: String::new(),
        frame: String::new(),
        messages: String::new(),
        menu: input::Menu::Hidden,
        panel: input::Panel::Closed,
        targets: vec!["input.scrolled".into()],
        roles: vec!["bold".into(), "accent".into(), "muted".into()],
    };
    add(
        "ui.conversation",
        chat::CONVERSATION.modules,
        include_str!("../../../../extensions/src/conversation.gleam"),
        Surface::Conversation,
    )?;
    add(
        "ui.activityline",
        chat::ACTIVITY.modules,
        include_str!("../../../../extensions/src/activityline.gleam"),
        Surface::Activity,
    )?;
    add(
        "ui.messages",
        chat::MESSAGES.modules,
        include_str!("../../../../extensions/src/messages.gleam"),
        Surface::Messages,
    )?;
    add(
        "ui.tools",
        chat::TOOLS.modules,
        include_str!("../../../../extensions/src/tool_view.gleam"),
        Surface::Tools,
    )?;
    add(
        "ui.statusline",
        status::VIEW.modules,
        include_str!("../../../../extensions/src/statusline.gleam"),
        Surface::Status,
    )?;
    add(
        "ui.cache",
        cache::VIEW.modules,
        include_str!("../../../../extensions/src/cache.gleam"),
        Surface::Cache,
    )?;
    add(
        "ui.context",
        context::VIEW.modules,
        include_str!("../../../../extensions/src/context.gleam"),
        Surface::Context,
    )?;
    add(
        "ui.block.block",
        panel::VIEW.modules,
        include_str!("../../../../extensions/src/block.gleam"),
        Surface::Panel,
    )?;
    let facts = Box::new(facts);
    let editor = Surface::Input(facts);
    add(
        "ui.editor",
        input::VIEW.modules,
        include_str!("../../../../extensions/src/input.gleam"),
        editor,
    )?;
    add(
        "ui.layout",
        layout::VIEW.modules,
        include_str!("../../../../extensions/src/layout.gleam"),
        Surface::Layout,
    )?;
    add(
        "ui.interface",
        interface::VIEW.modules,
        include_str!("../../../../extensions/src/interface.gleam"),
        Surface::Interface,
    )?;
    add(
        "ui.help",
        commands::HELP.modules,
        include_str!("../../../../extensions/src/help.gleam"),
        Surface::Help,
    )?;
    add(
        "ui.log",
        tools::LOG.modules,
        include_str!("../../../../extensions/src/agent.gleam"),
        Surface::Log,
    )?;
    add(
        "ui.theme",
        theme::VIEW.modules,
        include_str!("../../../../extensions/src/theme.gleam"),
        Surface::Theme,
    )?;
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::Surface;
    use crate::primitives::Module;
    fn check(modules: Vec<Module>, surface: Surface) -> Result<(), String> {
        let program = crate::compiler::standalone(&modules)?;
        let catalog = super::render(&program, &modules, &surface)?;
        assert!(!catalog.is_empty());
        Ok(())
    }
    #[test]
    fn reject_missing_empty_duplicate_and_unrenderable_scenarios() {
        let source = include_str!("../../../../extensions/src/layout.gleam");
        let sample = "scenario.Scenario(\"same\", l.Resized(l.Size(60,18)))";
        for body in [
            "[]".to_owned(),
            format!("[{sample},{sample}]"),
            "[scenario.Scenario(\"bad name\", l.Initial)]".to_owned(),
            "[scenario.Scenario(\"wrong\", 0)]".to_owned(),
        ] {
            let mut modules = (super::layout::VIEW.modules)(source);
            for module in &mut modules {
                if module.name == "pank/sample_layout" {
                    module.source = format!(
                        "import pank/scenario\nimport pank/layout as l\npub fn layout() {{ {body} }}"
                    );
                }
            }
            assert!(check(modules, Surface::Layout).is_err());
        }
        let mut missing = (super::layout::VIEW.modules)(source);
        missing.retain(|module| module.name != "pank/sample_layout");
        assert!(check(missing, Surface::Layout).is_err());
        let broken = "import pank/layout as l\npub fn render(size: l.Viewport) -> l.Layout { case size { l.Initial -> l.Layout(1,1,1,[]) l.Resized(_) -> panic as \"bad preview\" } }";
        assert!(check((super::layout::VIEW.modules)(broken), Surface::Layout).is_err());
    }

    #[test]
    fn bundled_ui_scenarios_render() -> Result<(), String> {
        assert!(!super::bundled()?.is_empty());
        Ok(())
    }
}
