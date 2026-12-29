use crate::boundary;
use crate::run::Value;
use gleam_core::{
    ast::TypedModule,
    type_::{PRELUDE_MODULE_NAME, Type},
};

pub type Field<T> = (&'static str, fn(&T) -> Value);

pub fn encode<T, const N: usize>(data: &T, fields: [Field<T>; N]) -> Value {
    let values = fields.map(|(_, read)| read(data));
    boundary::variant(0, values)
}

fn type_name(t: &std::sync::Arc<Type>, local: &str) -> Result<String, String> {
    let link = t.clone();
    let resolved = gleam_core::type_::collapse_links(link);
    match resolved.as_ref() {
        Type::Named {
            module,
            name,
            arguments,
            ..
        } => {
            let mut result = if module == local || module == PRELUDE_MODULE_NAME {
                name.to_string()
            } else {
                format!("{module}.{name}")
            };
            if !arguments.is_empty() {
                let args = arguments
                    .iter()
                    .map(|t| type_name(t, local))
                    .collect::<Result<Vec<_>, _>>()?;
                result.push_str(&format!("({})", args.join(",")));
            }
            Ok(result)
        }
        Type::Var { .. } => {
            let variable = "a".into();
            Ok(variable)
        }
        _ => Err(format!("{local}.gleam: unsupported contract type")),
    }
}

pub fn record<T, const N: usize>(
    module: &TypedModule,
    name: &str,
    fields: [Field<T>; N],
) -> Result<(), String> {
    let labels = fields.map(|(label, _)| label);
    variants(module, name, &[(name, &labels)])
}

pub fn variants(
    module: &TypedModule,
    name: &str,
    expected: &[(&str, &[&str])],
) -> Result<(), String> {
    let path = &module.name;
    let custom = module
        .definitions
        .custom_types
        .iter()
        .find(|ty| ty.name == name)
        .ok_or_else(|| format!("{path}.gleam: missing contract type {name}"))?;
    if custom.constructors.len() != expected.len() {
        return Err(format!("{path}.gleam: wrong constructor count for {name}"));
    }
    for (ctor, (variant, fields)) in custom.constructors.iter().zip(expected) {
        if ctor.name != *variant || ctor.arguments.len() != fields.len() {
            return Err(format!(
                "{path}.gleam: expected {variant} with {} fields",
                fields.len()
            ));
        }
        for (arg, field) in ctor.arguments.iter().zip(*fields) {
            let ty = type_name(&arg.type_, path)?;
            let actual = match &arg.label {
                Some((_, label)) => format!("{label}: {ty}"),
                None => ty,
            };
            if actual != *field {
                return Err(format!(
                    "{path}.gleam: {variant} expected {field}, found {actual}"
                ));
            }
        }
    }
    Ok(())
}
