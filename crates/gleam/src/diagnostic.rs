use crate::{primitives::Module, run};
use codespan_reporting::files::{Files, SimpleFile};

pub fn diagnostic(error: run::Error, modules: &[Module]) -> String {
    let Some(module) = modules
        .iter()
        .find(|module| error.module.as_deref() == Some(&module.name))
    else {
        return error.message;
    };
    let file = SimpleFile::new(&module.name, &module.source);
    match file.location((), error.start as usize) {
        Ok(loc) => format!(
            "{}.gleam:{}:{}: {}",
            module.name, loc.line_number, loc.column_number, error.message
        ),
        Err(cause) => format!(
            "{}.gleam byte {}: {} ({cause})",
            module.name, error.start, error.message
        ),
    }
}
