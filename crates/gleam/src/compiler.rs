use crate::primitives::{Module, Profile};
use crate::{check, lower, run};
use ecow::EcoString;
use gleam_core::{
    build::Target,
    type_::{ModuleInterface, PRELUDE_MODULE_NAME},
};
use std::{
    collections::HashMap,
    rc::{Rc, Weak},
    time::Instant,
};

struct Checked {
    source: String,
    imports: Vec<(EcoString, Weak<Checked>)>,
    interface: ModuleInterface,
    shapes: lower::Shapes,
    functions: run::Program,
}

type Graph = HashMap<EcoString, Rc<Checked>>;

pub struct Compiler {
    prelude: check::Checker,
    cache: Graph,
}

pub fn new() -> Compiler {
    Compiler {
        prelude: check::new(),
        cache: Graph::new(),
    }
}

fn reusable(cache: &Graph, current: &Graph, name: &EcoString, source: &str) -> Option<Rc<Checked>> {
    let cached = cache.get(name).cloned()?;
    if cached.source != source {
        return None;
    }
    for (dependency, revision) in &cached.imports {
        let previous = revision.upgrade()?;
        let active = current.get(dependency)?;
        if !Rc::ptr_eq(&previous, active) {
            return None;
        }
    }
    Some(cached)
}

fn compile_module(
    current: &Graph,
    checker: &check::Checker,
    linker: &mut lower::Shapes,
    module: &Module,
    profile: &mut Profile,
) -> Result<Rc<Checked>, String> {
    let start = Instant::now();
    let parsed = check::parse(&module.name, &module.source)?;
    profile.parse += start.elapsed();
    let start = Instant::now();
    let dependencies = parsed.dependencies(Target::Erlang);
    profile.imports += start.elapsed();
    let start = Instant::now();
    let typed = check::infer(checker, parsed, &module.source)?;
    crate::adapters::validate(&typed)?;
    profile.check += start.elapsed();
    let start = Instant::now();
    let imports = dependencies
        .into_iter()
        .filter(|(name, _)| name != PRELUDE_MODULE_NAME)
        .map(|(name, _)| {
            let checked = current
                .get(&name)
                .ok_or_else(|| format!("{}.gleam: Missing import: {name}", module.name))?;
            Ok((name, Rc::downgrade(checked)))
        })
        .collect::<Result<Vec<_>, String>>()?;
    profile.imports += start.elapsed();
    let start = Instant::now();
    let sources = std::slice::from_ref(module);
    let (shapes, functions) = lower::lower(linker, &typed)
        .map_err(|error| crate::diagnostic::diagnostic(error, sources))?;
    profile.lower += start.elapsed();
    let name = module.name.clone();
    profile.checked.push(name);
    let checked = Rc::new(Checked {
        source: module.source.clone(),
        imports,
        interface: typed.type_info,
        shapes,
        functions,
    });
    Ok(checked)
}

pub fn standalone(modules: &[Module]) -> Result<run::Program, String> {
    let mut compiler = new();
    let mut profile = Profile::default();
    compile(&mut compiler, modules, &mut profile)
}

pub fn compile(
    compiler: &mut Compiler,
    modules: &[Module],
    profile: &mut Profile,
) -> Result<run::Program, String> {
    let mut checker = compiler.prelude.clone();
    let mut linker = lower::prelude();
    let mut current = Graph::new();
    let mut program = run::Program::new();
    for module in modules {
        let start = Instant::now();
        let name: EcoString = module.name.as_str().into();
        if checker.interfaces.contains_key(&name) {
            return Err(format!("Duplicate module: {name}"));
        }
        let cached = reusable(&compiler.cache, &current, &name, &module.source);
        if let Some(checked) = &cached {
            lower::link(&mut linker, &checked.shapes);
        }
        profile.imports += start.elapsed();
        let checked = match cached {
            Some(checked) => checked,
            None => compile_module(&current, &checker, &mut linker, module, profile)?,
        };
        let start = Instant::now();
        let key = name.clone();
        let interface = checked.interface.clone();
        checker.interfaces.insert(key, interface);
        let functions = checked
            .functions
            .iter()
            .map(|(name, body)| (name.clone(), body.clone()));
        program.extend(functions);
        current.insert(name, checked);
        profile.imports += start.elapsed();
    }
    remember(&mut compiler.cache, current, modules);
    Ok(program)
}

fn remember(cache: &mut Graph, mut current: Graph, modules: &[Module]) {
    const MAX_CACHED_MODULES: usize = 256;
    cache.retain(|name, _| !current.contains_key(name));
    if cache.len() + current.len() > MAX_CACHED_MODULES {
        cache.clear();
    }
    for module in modules.iter().take(MAX_CACHED_MODULES) {
        let name = module.name.as_str();
        if let Some((name, checked)) = current.remove_entry(name) {
            cache.insert(name, checked);
        }
    }
}
