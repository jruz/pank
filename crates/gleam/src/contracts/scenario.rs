use super::{
    Feature, Request, cache, chat, commands, context, input, interface, layout, panel, status,
    theme, tools,
};
use crate::{
    Call, Error, Module, boundary, domain,
    run::{self, Value},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
pub(crate) enum Surface {
    Activity,
    Cache,
    Conversation,
    Context,
    Help,
    Input(Box<input::Facts>),
    Interface,
    Layout,
    Log,
    Messages,
    Panel,
    Status,
    Theme,
    Tools,
}

#[derive(Serialize, Deserialize)]
pub enum Preview {
    Activity(chat::ActivityOutput),
    Cache(cache::Notice),
    Conversation(Vec<String>, chat::ConversationOutput),
    Context(context::Panel),
    Help(commands::HelpView),
    Input(Vec<String>, Box<input::View>),
    Interface(Box<interface::Interface>),
    Layout(layout::Size, layout::Layout),
    Log { heading: String, text: String },
    Messages(Vec<chat::MessageRow>),
    Notice(String),
    Panel(panel::Rows),
    Status(domain::Rows),
    Theme(theme::Theme),
    Tools(chat::ToolsOutput),
}

pub type Catalog = BTreeMap<String, Preview>;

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
        _ => return Ok(Catalog::new()),
    };
    let call = Call::Request(Request::Scenarios(surface));
    crate::invoke(&mut feature.program, call, 0).await
}

fn populated<T>(value: Option<T>) -> Result<T, String> {
    value.ok_or_else(|| "Missing scenario output".into())
}

fn with_text(data: Value) -> Result<(Vec<String>, Value), String> {
    let Value::Tuple(pair) = data else {
        return Err("Expected a snapshot with text".into());
    };
    let [Value::List(lines), snapshot] = pair.as_ref() else {
        return Err("Expected text and snapshot".into());
    };
    let text = run::items(lines)
        .map(|line| match line {
            Value::Text(body) => Ok(body.to_string()),
            _ => Err("Expected text".to_owned()),
        })
        .collect::<Result<_, _>>()?;
    Ok((text, snapshot.clone()))
}

fn project(
    program: &run::Program,
    modules: &[Module],
    surface: &Surface,
    data: Value,
) -> Result<Preview, String> {
    match surface {
        Surface::Activity => chat::activity(program, modules, data).map(Preview::Activity),
        Surface::Cache => cache::snapshot(program, modules, data).map(Preview::Cache),
        Surface::Context => context::sample(program, modules, data).map(Preview::Context),
        Surface::Conversation => {
            let (text, input) = with_text(data)?;
            let output = chat::conversation(program, modules, input)?;
            if text.len() != output.items.len() {
                return Err("Missing conversation text".into());
            }
            Ok(Preview::Conversation(text, output))
        }
        Surface::Help => commands::render_help(program, modules)
            .and_then(populated)
            .map(Preview::Help),
        Surface::Input(facts) => {
            let (draft, input) = with_text(data)?;
            let view = input::snapshot(program, modules, input, facts)?;
            Ok(Preview::Input(draft, Box::new(view)))
        }
        Surface::Interface => interface::snapshot(program, modules, data)
            .and_then(populated)
            .map(Box::new)
            .map(Preview::Interface),
        Surface::Layout => {
            let size = layout::dimensions(&data)?;
            let layout = layout::snapshot(program, modules, data).and_then(populated)?;
            Ok(Preview::Layout(size, layout))
        }
        Surface::Log => {
            let (lines, event) = with_text(data)?;
            let heading = tools::handle(program, modules, event)?;
            let heading = serde_json::from_value(heading).map_err(|error| error.to_string())?;
            Ok(Preview::Log {
                heading,
                text: lines.join("\n"),
            })
        }
        Surface::Messages => chat::messages(program, modules, data).map(Preview::Messages),
        Surface::Panel => panel::snapshot(program, modules, data).map(Preview::Panel),
        Surface::Status => status::snapshot(program, modules, data).map(Preview::Status),
        Surface::Theme => theme::render(program, modules)
            .and_then(populated)
            .map(Preview::Theme),
        Surface::Tools => chat::tools(program, modules, data).map(Preview::Tools),
    }
}

fn collect(
    catalog: &mut Catalog,
    values: Value,
    render: impl Fn(Value) -> Result<Preview, String>,
) -> Result<(), String> {
    let Value::List(items) = values else {
        return Err("Expected scenarios".into());
    };
    let before = catalog.len();
    for item in run::items(&items) {
        let Value::Record(record) = item else {
            return Err("Expected a scenario".into());
        };
        let [Value::Text(name), data] = record.fields.as_ref() else {
            return Err("Expected a named scenario".into());
        };
        if name.is_empty()
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return Err(format!("Invalid scenario name: {name:?}"));
        }
        let output = render(data.clone()).map_err(|reason| format!("Scenario {name}: {reason}"))?;
        if catalog.insert(name.to_string(), output).is_some() {
            return Err(format!("Duplicate scenario: {name}"));
        }
    }
    if catalog.len() == before {
        return Err("Provide at least one UI scenario".into());
    }
    Ok(())
}

pub(super) fn render(
    program: &run::Program,
    modules: &[Module],
    surface: &Surface,
) -> Result<Catalog, String> {
    let mut catalog = Catalog::new();
    let values = boundary::enter(program, modules, "scenarios", Value::Nil)?;
    collect(&mut catalog, values, |input| {
        project(program, modules, surface, input)
    })?;
    let notice = match surface {
        Surface::Context => context::notice,
        Surface::Interface => interface::notice,
        _ => return Ok(catalog),
    };
    let notices = boundary::enter(program, modules, "notices", Value::Nil)?;
    collect(&mut catalog, notices, |input| {
        notice(program, modules, input).map(Preview::Notice)
    })?;
    Ok(catalog)
}

fn compile(modules: &[Module]) -> Result<run::Program, String> {
    let program = crate::compiler::compile(
        &mut crate::compiler::new(),
        modules,
        &mut crate::Profile::default(),
    )?;
    Ok(program)
}

pub fn bundled() -> Result<Catalog, String> {
    let mut all = Catalog::new();
    let mut add = |owner: &str, modules: Vec<Module>, surface: Surface| -> Result<(), String> {
        let program = compile(&modules)?;
        let catalog = render(&program, &modules, &surface)?;
        all.extend(
            catalog
                .into_iter()
                .map(|(name, view)| (format!("{owner}.{name}"), view)),
        );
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
        (chat::CONVERSATION.modules)(include_str!(
            "../../../../extensions/src/conversation.gleam"
        )),
        Surface::Conversation,
    )?;
    add(
        "ui.activityline",
        (chat::ACTIVITY.modules)(include_str!(
            "../../../../extensions/src/activityline.gleam"
        )),
        Surface::Activity,
    )?;
    add(
        "ui.messages",
        (chat::MESSAGES.modules)(include_str!("../../../../extensions/src/messages.gleam")),
        Surface::Messages,
    )?;
    add(
        "ui.tools",
        (chat::TOOLS.modules)(include_str!("../../../../extensions/src/tool_view.gleam")),
        Surface::Tools,
    )?;
    add(
        "ui.statusline",
        (status::VIEW.modules)(include_str!("../../../../extensions/src/statusline.gleam")),
        Surface::Status,
    )?;
    add(
        "ui.cache",
        (cache::VIEW.modules)(include_str!("../../../../extensions/src/cache.gleam")),
        Surface::Cache,
    )?;
    add(
        "ui.context",
        (context::VIEW.modules)(include_str!("../../../../extensions/src/context.gleam")),
        Surface::Context,
    )?;
    add(
        "ui.block.block",
        (panel::VIEW.modules)(include_str!("../../../../extensions/src/block.gleam")),
        Surface::Panel,
    )?;
    add(
        "ui.editor",
        (input::VIEW.modules)(include_str!("../../../../extensions/src/input.gleam")),
        Surface::Input(Box::new(facts)),
    )?;
    add(
        "ui.layout",
        (layout::VIEW.modules)(include_str!("../../../../extensions/src/layout.gleam")),
        Surface::Layout,
    )?;
    add(
        "ui.interface",
        (interface::VIEW.modules)(include_str!("../../../../extensions/src/interface.gleam")),
        Surface::Interface,
    )?;
    add(
        "ui.help",
        (commands::HELP.modules)(include_str!("../../../../extensions/src/help.gleam")),
        Surface::Help,
    )?;
    add(
        "ui.log",
        (tools::LOG.modules)(include_str!("../../../../extensions/src/agent.gleam")),
        Surface::Log,
    )?;
    add(
        "ui.theme",
        (theme::VIEW.modules)(include_str!("../../../../extensions/src/theme.gleam")),
        Surface::Theme,
    )?;
    Ok(all)
}

pub fn listener_previews(
    source: &str,
) -> Result<BTreeMap<String, super::listener::Preview>, String> {
    use super::listener;
    let modules = (listener::LISTENER.modules)(source);
    let program = crate::compiler::compile(
        &mut crate::compiler::new(),
        &modules,
        &mut crate::Profile::default(),
    )?;
    match listener::answer(&program, &modules, listener::Request::Register)? {
        listener::Reply::Registered { scenarios, .. } => Ok(scenarios),
        listener::Reply::Updated { .. } => Err("Expected registration".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::Surface;
    use crate::Module;
    fn check(modules: Vec<Module>, surface: Surface) -> Result<(), String> {
        let program = super::compile(&modules)?;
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
