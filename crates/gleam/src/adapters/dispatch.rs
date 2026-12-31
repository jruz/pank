use super::{
    account, accounts, cache, chat, commands, config, context, editor, input, instructions,
    interface, layout, lifecycle, listener, panel, provider, scenario, sources, status, stop,
    theme, tools,
};
use crate::{primitives::Module, request::Request, run};
pub(crate) fn answer(
    program: &run::Program,
    modules: &[Module],
    request: Request,
) -> Result<Vec<u8>, rmp_serde::encode::Error> {
    match request {
        Request::Scenarios(surface) => {
            let result = scenario::render(program, modules, &surface);
            rmp_serde::to_vec(&result)
        }
        Request::Cache(input) => {
            let result = cache::render(program, modules, input);
            rmp_serde::to_vec(&result)
        }
        Request::Chat(input) => chat::answer(program, modules, *input),
        Request::Context(input) => context::answer(program, modules, *input),
        Request::Accounts(request) => {
            let result = accounts::handle(program, modules, request);
            rmp_serde::to_vec(&result)
        }
        Request::Config => {
            let result = config::settings(program, modules);
            rmp_serde::to_vec(&result)
        }
        Request::Feedback(event) => {
            let result = interface::feedback(program, modules, event);
            rmp_serde::to_vec(&result)
        }
        Request::Instructions(request) => {
            let result = instructions::answer(program, modules, request);
            rmp_serde::to_vec(&result)
        }
        Request::Interface(prompt) => {
            let result = interface::render(program, modules, &prompt);
            rmp_serde::to_vec(&result)
        }
        Request::Layout(size) => {
            let result = layout::render(program, modules, size);
            rmp_serde::to_vec(&result)
        }
        Request::Lifecycle(request) => {
            let result = lifecycle::answer(program, modules, request);
            rmp_serde::to_vec(&result)
        }
        Request::Listener(request) => {
            let result = listener::answer(program, modules, request);
            rmp_serde::to_vec(&result)
        }
        Request::Models(request) => {
            let result = config::models(program, modules, request);
            rmp_serde::to_vec(&result)
        }
        Request::Panel(snapshot) => {
            let result = panel::render(program, modules, &snapshot);
            rmp_serde::to_vec(&result)
        }
        Request::Sources(files) => {
            let result = sources::render(program, modules, &files);
            rmp_serde::to_vec(&result)
        }
        Request::Stop(request) => {
            let result = stop::answer(program, modules, request);
            rmp_serde::to_vec(&result)
        }
        Request::Tools(event) => {
            let result = tools::answer(program, modules, *event);
            rmp_serde::to_vec(&result)
        }
        Request::Theme => {
            let result = theme::render(program, modules);
            rmp_serde::to_vec(&result)
        }
        Request::Keys => {
            let result = editor::keys(program, modules);
            rmp_serde::to_vec(&result)
        }
        Request::Mouse => {
            let result = editor::mouse(program, modules);
            rmp_serde::to_vec(&result)
        }
        Request::Input(data) => {
            let result = input::render(program, modules, &data);
            rmp_serde::to_vec(&result)
        }
        Request::Account(event) => {
            let result = account::update(program, modules, &event);
            rmp_serde::to_vec(&result)
        }
        Request::Provider(event) => {
            let result = provider::handle(program, modules, &event);
            rmp_serde::to_vec(&result)
        }
        Request::Status(status) => {
            let result = status::render(program, modules, &status);
            rmp_serde::to_vec(&result)
        }
        Request::Commands(request) => commands::answer(program, modules, *request),
    }
}
