use ecow::EcoString;
use gleam_core::{
    Error,
    analyse::{ModuleAnalyzerConstructor, TargetSupport},
    ast::TypedModule,
    build::{Origin, Outcome, Target},
    config::PackageConfig,
    error::FailedModule,
    parse,
    type_::{ModuleInterface, PRELUDE_MODULE_NAME, build_prelude, printer::Names},
    uid::UniqueIdGenerator,
    warning::{TypeWarningEmitter, WarningEmitter},
};
use pank_gleam::Module;
use src_span::LineNumbers;
use std::collections::{HashMap, HashSet};

struct Checker {
    config: PackageConfig,
    ids: UniqueIdGenerator,
    interfaces: imbl::HashMap<EcoString, ModuleInterface>,
}

pub fn check(modules: &[Module]) -> Result<Vec<TypedModule>, String> {
    let ids = UniqueIdGenerator::new();
    let prelude = build_prelude(&ids);
    let config = PackageConfig {
        name: "pank".into(),
        ..PackageConfig::default()
    };
    let prelude_name = PRELUDE_MODULE_NAME.into();
    let mut checker = Checker {
        config,
        ids,
        interfaces: imbl::HashMap::unit(prelude_name, prelude),
    };
    modules
        .iter()
        .map(|Module { name, source }| {
            let name = name.as_str();
            let key = EcoString::from(name);
            if checker.interfaces.contains_key(&key) {
                return Err(format!("Duplicate module: {name}"));
            }
            let typed = module(&checker, name, source)?;
            let interface = typed.type_info.clone();
            checker.interfaces.insert(key, interface);
            Ok(typed)
        })
        .collect()
}

fn rejected(
    name: &str,
    source: &str,
    names: Names,
    outcome: Vec<gleam_core::type_::Error>,
) -> String {
    let Ok(errors) = outcome.try_into() else {
        return format!("{name}.gleam: checker failed without diagnostics");
    };
    let failed = FailedModule {
        errors,
        names: Box::new(names),
        path: format!("{name}.gleam").into(),
        src: source.into(),
    };
    let error = Error::Type {
        failed_modules: HashMap::from([(name.into(), failed)]),
        skipped_modules: Vec::new(),
    };
    error.pretty_string()
}

fn module(checker: &Checker, name: &str, source: &str) -> Result<TypedModule, String> {
    let warnings = WarningEmitter::null();
    let path = format!("{name}.gleam");
    let file = path.as_str().into();
    let parsed = parse::parse_module(file, source, &warnings);
    let mut untyped = match parsed {
        Ok(parsed) => parsed.module,
        Err(error) => {
            let error = Error::Parse {
                error: Box::new(error),
                path: path.into(),
                src: source.into(),
            };
            let message = error.pretty_string();
            return Err(message);
        }
    };
    untyped.name = name.into();
    let lines = LineNumbers::new(source);
    let file = path.into();
    let outcome = ModuleAnalyzerConstructor::<()> {
        dev_dependencies: &HashSet::new(),
        direct_dependencies: &HashMap::new(),
        ids: &checker.ids,
        importable_modules: &checker.interfaces,
        origin: Origin::Src,
        package_config: &checker.config,
        target: Target::Erlang,
        target_support: TargetSupport::NotEnforced,
        warnings: &TypeWarningEmitter::null(),
    }
    .infer_module(untyped, lines, file);
    let (names, errors) = match outcome {
        Outcome::Ok(module) => return Ok(module),
        Outcome::PartialFailure(module, errors) => (module.names, errors),
        Outcome::TotalFailure(errors) => (Names::new(), errors),
    };
    let errors = errors.into();
    let diagnostic = rejected(name, source, names, errors);
    Err(diagnostic)
}
