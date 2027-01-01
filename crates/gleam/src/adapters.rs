pub(crate) mod account;
pub(crate) mod accounts;
pub(crate) mod cache;
pub(crate) mod catalog;
pub(crate) mod chat;
pub(crate) mod commands;
pub(crate) mod config;
pub(crate) mod context;
pub(crate) mod dispatch;
mod document;
pub(crate) mod editor;
pub(crate) mod input;
pub(crate) mod instructions;
pub(crate) mod interface;
pub(crate) mod layout;
pub(crate) mod lifecycle;
pub(crate) mod listener;
pub(crate) mod modal;
pub(crate) mod panel;
pub(crate) mod provider;
pub(crate) mod scenario;
pub(crate) mod sources;
pub(crate) mod status;
pub(crate) mod stop;
pub(crate) mod theme;
pub(crate) mod tools;
mod ui_schema;

use crate::{boundary, schema};
pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    match module.name.as_str() {
        "pank/chat" => chat::validate(module),
        "pank/context" => context::validate(module),
        "pank/accounts" => accounts::validate(module),
        "pank/config" => config::validate(module),
        "pank/editor" => editor::validate(module),
        "pank/input" => input::validate(module),
        "pank/instructions" => instructions::validate(module),
        "pank/interface" => interface::validate(module),
        "pank/layout" => layout::validate(module),
        "pank/lifecycle" => lifecycle::validate(module),
        "pank/listener" => listener::validate(module),
        "pank/panel" => panel::validate(module),
        "pank/sources" => sources::validate(module),
        "pank/account" => account::validate(module),
        "pank/document" => document::validate(module),
        "pank/provider" => provider::validate(module),
        "pank/status" => ui_schema::validate(module),
        "pank/stop" => stop::validate(module),
        "pank/tools" => tools::validate(module),
        "pank/theme" => theme::validate(module),
        "pank/commands" => commands::validate(module),
        "pank/help" => commands::validate_help(module),
        "pank/facts" => boundary::validate_facts(module),
        "pank/actions" => {
            schema::variants(
                module,
                "Event",
                &[
                    (
                        "Selected",
                        &[
                            "provider: pank/facts.ProviderId",
                            "model: pank/facts.ModelId",
                        ],
                    ),
                    ("Resized", &["width: pank/facts.Columns"]),
                ],
            )?;
            schema::variants(
                module,
                "Effect",
                &[
                    (
                        "Select",
                        &[
                            "provider: pank/facts.ProviderId",
                            "model: pank/facts.ModelId",
                        ],
                    ),
                    ("Shell", &["command: String"]),
                ],
            )
        }
        _ => Ok(()),
    }
}
