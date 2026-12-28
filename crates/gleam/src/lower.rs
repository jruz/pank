use super::run::{Arm, Code, Error, Function, Name, Pattern, Program, Record, Shape, Value, fault};
use ecow::EcoString;
use gleam_core::{
    analyse::Inferred,
    ast::{
        ArgNames, AssignName, CallArg, ClauseGuard, Constant, Pattern as Ast, Statement,
        TypedClause, TypedClauseGuard, TypedConstant, TypedExpr, TypedModule, TypedPattern,
        TypedStatement,
    },
    type_::{
        ModuleValueConstructor, PRELUDE_MODULE_NAME, ValueConstructor, ValueConstructorVariant,
    },
};
use std::{collections::HashMap, rc::Rc};

pub type Shapes = HashMap<Name, Rc<Shape>>;
#[derive(Default)]
struct Scope {
    names: Vec<(EcoString, usize)>,
    slots: usize,
}

struct Lowering<'a> {
    module: &'a EcoString,
    linker: &'a Shapes,
    scope: Scope,
}

pub fn prelude() -> Shapes {
    let mut shapes = Shapes::new();
    for (index, name) in ["Ok", "Error"].into_iter().enumerate() {
        let key = (PRELUDE_MODULE_NAME.into(), name.into());
        let shape = Rc::new(Shape { index, arity: 1 });
        shapes.insert(key, shape);
    }
    shapes
}

pub fn link(linker: &mut Shapes, shapes: &Shapes) {
    let entries = shapes
        .iter()
        .map(|(name, shape)| (name.clone(), shape.clone()));
    linker.extend(entries);
}

pub fn lower(linker: &mut Shapes, module: &TypedModule) -> Result<(Shapes, Program), Error> {
    let mut shapes = Shapes::new();
    let mut program = Program::new();
    for custom in &module.definitions.custom_types {
        for (index, constructor) in custom.constructors.iter().enumerate() {
            let key = (module.name.clone(), constructor.name.clone());
            let arity = constructor.arguments.len();
            let shape = Rc::new(Shape { index, arity });
            shapes.insert(key, shape);
        }
    }
    link(linker, &shapes);
    validate(linker, module, &mut program)
        .map_err(|error| super::run::in_module(error, &module.name))?;
    Ok((shapes, program))
}

fn validate(shapes: &Shapes, module: &TypedModule, program: &mut Program) -> Result<(), Error> {
    for constant in &module.definitions.constants {
        constant_code(shapes, &constant.value)?;
    }
    for function in &module.definitions.functions {
        let start = function.location.start;
        if function.external_erlang.is_some() || function.external_javascript.is_some() {
            let result = fault("External functions are not supported", start);
            return Err(result);
        }
        let Some((_, name)) = &function.name else {
            let result = fault("Expected a named function", start);
            return Err(result);
        };
        let mut lowering = Lowering {
            module: &module.name,
            linker: shapes,
            scope: Scope::default(),
        };
        for argument in &function.arguments {
            parameter(&mut lowering.scope, &argument.names);
        }
        let body = statements(&mut lowering, &function.body)?;
        let key = (module.name.clone(), name.clone());
        let entry = function.publicity.is_public() && function.arguments.is_empty();
        let function = Rc::new(Function {
            body,
            slots: lowering.scope.slots,
            module: module.name.clone(),
            entry,
            start,
        });
        program.insert(key, function);
    }
    Ok(())
}

fn global(module: &EcoString, name: &EcoString) -> Code {
    Code::Global((module.clone(), name.clone()))
}

fn bind(scope: &mut Scope, name: &EcoString) -> usize {
    let slot = scope.slots;
    scope.slots += 1;
    scope.names.push((name.clone(), slot));
    slot
}

fn parameter(scope: &mut Scope, names: &ArgNames) {
    match names.get_variable_name() {
        Some(name) => {
            bind(scope, name);
        }
        None => scope.slots += 1,
    }
}

fn local(scope: &Scope, name: &str, start: u32) -> Result<usize, Error> {
    let found = scope.names.iter().rev().find(|(known, _)| known == name);
    let (_, slot) = found.ok_or_else(|| fault(format!("Unbound variable: {name}"), start))?;
    Ok(*slot)
}

fn integer(number: &impl ToString, start: u32) -> Result<i64, Error> {
    let digits = number.to_string();
    digits
        .parse()
        .map_err(|error| fault(format!("{digits} does not fit in 64 bits: {error}"), start))
}

fn unescaped(source: &str, start: u32) -> Result<Rc<str>, Error> {
    let size = source.len();
    let mut output = String::with_capacity(size);
    let mut letters = source.chars();
    while let Some(letter) = letters.next() {
        if letter != '\\' {
            output.push(letter);
            continue;
        }
        match letters.next() {
            Some('f') => output.push('\u{c}'),
            Some('n') => output.push('\n'),
            Some('r') => output.push('\r'),
            Some('t') => output.push('\t'),
            Some('u') => {
                let digits: String = letters
                    .by_ref()
                    .skip(1)
                    .take_while(|digit| *digit != '}')
                    .collect();
                let code = u32::from_str_radix(&digits, 16).map_err(|error| {
                    let message = error.to_string();
                    fault(message, start)
                })?;
                let ch =
                    char::from_u32(code).ok_or_else(|| fault("Invalid Unicode escape", start))?;
                output.push(ch);
            }
            other => output.extend(other),
        }
    }
    let text = output.into();
    Ok(text)
}

fn shape(linker: &Shapes, module: &str, name: &str) -> Rc<Shape> {
    linker[&(module.into(), name.into())].clone()
}

fn constructor(linker: &Shapes, module: &str, name: &str) -> Value {
    if module == PRELUDE_MODULE_NAME {
        match name {
            "False" => return Value::Boolean(false),
            "Nil" => return Value::Nil,
            "True" => return Value::Boolean(true),
            _ => {}
        }
    }
    let shape = shape(linker, module, name);
    if shape.arity == 0 {
        let fields = Box::default();
        let record = Rc::new(Record { fields, shape });
        return Value::Record(record);
    }
    Value::Constructor(shape)
}

fn invoke(callee: Code, codes: Vec<Code>) -> Code {
    let callee = Box::new(callee);
    Code::Call(callee, codes)
}

fn literals(linker: &Shapes, values: &[TypedConstant]) -> Result<Vec<Code>, Error> {
    values
        .iter()
        .map(|value| constant_code(linker, value))
        .collect()
}

fn constant_code(linker: &Shapes, value: &TypedConstant) -> Result<Code, Error> {
    let start = value.location().start;
    match value {
        Constant::Float { float_value, .. } => {
            let number = float_value.value();
            let value = Value::Float(number);
            let code = Code::Constant(value);
            Ok(code)
        }
        Constant::Int { int_value, .. } => integer(int_value, start)
            .map(Value::Integer)
            .map(Code::Constant),
        Constant::List { elements, tail, .. } => {
            let rest = tail
                .as_deref()
                .map(|tail| constant_code(linker, tail))
                .transpose()?;
            let elements = literals(linker, elements)?;
            let rest = rest.map(Box::new);
            let code = Code::List(elements, rest);
            Ok(code)
        }
        Constant::Record {
            arguments,
            record_constructor: Some(constructor),
            ..
        } => {
            let callee = variable(linker, None, constructor, "", start)?;
            let Some(arguments) = arguments else {
                return Ok(callee);
            };
            let codes = arguments
                .iter()
                .map(|argument| constant_code(linker, &argument.value))
                .collect::<Result<_, _>>()?;
            let result = invoke(callee, codes);
            Ok(result)
        }
        Constant::String { value, .. } => {
            unescaped(value, start).map(Value::Text).map(Code::Constant)
        }
        Constant::Tuple { elements, .. } => literals(linker, elements).map(Code::Tuple),
        Constant::Var {
            constructor: Some(constructor),
            name,
            ..
        } => variable(linker, None, constructor, name, start),
        _ => {
            let result = fault("this constant is not supported", start);
            Err(result)
        }
    }
}

fn variable(
    linker: &Shapes,
    scope: Option<&Scope>,
    value: &ValueConstructor,
    name: &str,
    start: u32,
) -> Result<Code, Error> {
    match &value.variant {
        ValueConstructorVariant::LocalVariable { .. } => {
            let scope = scope.ok_or_else(|| fault("Unexpected local in constant", start))?;
            local(scope, name, start).map(Code::Local)
        }
        ValueConstructorVariant::ModuleConstant { literal, .. } => constant_code(linker, literal),
        ValueConstructorVariant::ModuleFn { module, name, .. } => {
            let result = global(module, name);
            Ok(result)
        }
        ValueConstructorVariant::Record { module, name, .. } => {
            let value = constructor(linker, module, name);
            let code = Code::Constant(value);
            Ok(code)
        }
    }
}

fn target(scope: &mut Scope, name: &EcoString, floor: usize) -> usize {
    let known = scope.names[floor..].iter().find(|(other, _)| other == name);
    match known {
        Some((_, slot)) => *slot,
        None => bind(scope, name),
    }
}

fn patterns<'ast>(
    lowering: &mut Lowering<'_>,
    sources: impl Iterator<Item = &'ast TypedPattern>,
    floor: usize,
) -> Result<Vec<Pattern>, Error> {
    sources
        .map(|source| pattern(lowering, source, floor))
        .collect()
}

fn pattern(
    lowering: &mut Lowering<'_>,
    source: &TypedPattern,
    floor: usize,
) -> Result<Pattern, Error> {
    let start = source.location().start;
    match source {
        Ast::Assign {
            name,
            pattern: inner,
            ..
        } => {
            let inner = pattern(lowering, inner, floor)?;
            let slot = target(&mut lowering.scope, name, floor);
            let inner = Box::new(inner);
            let pattern = Pattern::As(slot, inner);
            Ok(pattern)
        }
        Ast::Constructor {
            arguments,
            constructor: Inferred::Known(known),
            ..
        } => match (known.module.as_str(), known.name.as_str()) {
            (PRELUDE_MODULE_NAME, "False") => {
                let result = Pattern::Boolean(false);
                Ok(result)
            }
            (PRELUDE_MODULE_NAME, "Nil") => Ok(Pattern::Any),
            (PRELUDE_MODULE_NAME, "True") => {
                let result = Pattern::Boolean(true);
                Ok(result)
            }
            _ => {
                let fields = arguments.iter().map(|argument| &argument.value);
                let fields = patterns(lowering, fields, floor)?;
                let result = Pattern::Record(known.constructor_index as usize, fields);
                Ok(result)
            }
        },
        Ast::Discard { .. } => Ok(Pattern::Any),
        Ast::Float { float_value, .. } => {
            let number = float_value.value();
            let pattern = Pattern::Float(number);
            Ok(pattern)
        }
        Ast::Int { int_value, .. } => integer(int_value, start).map(Pattern::Integer),
        Ast::List { elements, tail, .. } => {
            let items = elements.iter();
            let elements = patterns(lowering, items, floor)?;
            let rest = tail
                .as_ref()
                .map(|tail| pattern(lowering, &tail.pattern, floor))
                .transpose()?;
            let rest = rest.map(Box::new);
            let pattern = Pattern::List(elements, rest);
            Ok(pattern)
        }
        Ast::String { value, .. } => unescaped(value, start).map(Pattern::Text),
        Ast::StringPrefix {
            left_side_assignment,
            left_side_string,
            right_side_assignment,
            ..
        } => {
            let left = left_side_assignment
                .as_ref()
                .map(|assigned| target(&mut lowering.scope, &assigned.name, floor));
            let right = match right_side_assignment {
                AssignName::Discard(_) => None,
                AssignName::Variable(name) => {
                    let slot = target(&mut lowering.scope, name, floor);
                    Some(slot)
                }
            };
            let prefix = unescaped(left_side_string, start)?;
            let pattern = Pattern::Prefix(prefix, left, right);
            Ok(pattern)
        }
        Ast::Tuple { elements, .. } => {
            let items = elements.iter();
            patterns(lowering, items, floor).map(Pattern::Tuple)
        }
        Ast::Variable { name, .. } => {
            let slot = target(&mut lowering.scope, name, floor);
            let pattern = Pattern::Bind(slot);
            Ok(pattern)
        }
        _ => {
            let result = fault("this pattern is not supported", start);
            Err(result)
        }
    }
}

fn guard(lowering: &mut Lowering<'_>, source: &TypedClauseGuard) -> Result<Code, Error> {
    match source {
        ClauseGuard::BinaryOperator {
            left,
            operator: binary,
            right,
            ..
        } => {
            let sides = [guard(lowering, left)?, guard(lowering, right)?];
            let sides = Box::new(sides);
            let code = Code::Binary(*binary, sides);
            Ok(code)
        }
        ClauseGuard::Block { value, .. } => guard(lowering, value),
        ClauseGuard::Constant(value) => constant_code(lowering.linker, value),
        ClauseGuard::FieldAccess {
            container,
            index: Some(index),
            ..
        }
        | ClauseGuard::TupleIndex {
            index,
            tuple: container,
            ..
        } => {
            let container = guard(lowering, container)?;
            let container = Box::new(container);
            let code = Code::Field(container, *index as usize);
            Ok(code)
        }
        ClauseGuard::ModuleSelect { literal, .. } => constant_code(lowering.linker, literal),
        ClauseGuard::Not { expression, .. } => {
            guard(lowering, expression).map(Box::new).map(Code::Not)
        }
        ClauseGuard::Var { name, .. } => {
            local(&lowering.scope, name, source.location().start).map(Code::Local)
        }
        _ => {
            let error = fault("this guard is not supported", source.location().start);
            Err(error)
        }
    }
}

fn arm(lowering: &mut Lowering<'_>, clause: &TypedClause) -> Result<Arm, Error> {
    let floor = lowering.scope.names.len();
    let alternatives = clause
        .patterns()
        .map(|sources| {
            let items = sources.iter();
            patterns(lowering, items, floor)
        })
        .collect::<Result<_, _>>()?;
    let guard = clause
        .guard
        .as_ref()
        .map(|source| guard(lowering, source))
        .transpose()?;
    let then = expression(lowering, &clause.then)?;
    lowering.scope.names.truncate(floor);
    Ok(Arm {
        alternatives,
        guard,
        then,
    })
}

fn message(
    lowering: &mut Lowering<'_>,
    given: Option<&TypedExpr>,
    otherwise: &str,
) -> Result<Code, Error> {
    match given {
        Some(source) => expression(lowering, source),
        None => {
            let text = otherwise.into();
            let value = Value::Text(text);
            let code = Code::Constant(value);
            Ok(code)
        }
    }
}

fn statement(lowering: &mut Lowering<'_>, source: &TypedStatement) -> Result<Code, Error> {
    match source {
        Statement::Assert(assert) => {
            let value = expression(lowering, &assert.value)?;
            let given = assert.message.as_ref();
            let text = message(lowering, given, "the assertion failed")?;
            let text = Box::new(text);
            let failure = Code::Fail(text, assert.location.start);
            let done = Code::Constant(Value::Nil);
            let result = branch(value, done, failure);
            Ok(result)
        }
        Statement::Assignment(assignment) => {
            if let gleam_core::ast::AssignmentKind::Assert {
                message: Some(_), ..
            } = &assignment.kind
            {
                let error = fault(
                    "Custom let assert messages are not supported",
                    assignment.location.start,
                );
                return Err(error);
            }
            let value = expression(lowering, &assignment.value)?;
            let floor = lowering.scope.names.len();
            let target = pattern(lowering, &assignment.pattern, floor)?;
            let value = Box::new(value);
            let code = Code::Let(target, value, assignment.location.start);
            Ok(code)
        }
        Statement::Expression(source) => expression(lowering, source),
        Statement::Use(used) => expression(lowering, &used.call),
    }
}

fn branch(test: Code, then: Code, otherwise: Code) -> Code {
    let arm = |pattern, then| Arm {
        alternatives: vec![vec![pattern]],
        guard: None,
        then,
    };
    let arms = vec![
        arm(Pattern::Boolean(true), then),
        arm(Pattern::Any, otherwise),
    ];
    Code::Case(vec![test], arms)
}

fn statements(lowering: &mut Lowering<'_>, sources: &[TypedStatement]) -> Result<Code, Error> {
    let floor = lowering.scope.names.len();
    let mut codes = sources
        .iter()
        .map(|source| statement(lowering, source))
        .collect::<Result<Vec<_>, _>>()?;
    lowering.scope.names.truncate(floor);
    if codes.len() == 1 {
        let code = codes.remove(0);
        return Ok(code);
    }
    let result = Code::Block(codes);
    Ok(result)
}

fn expressions<'ast>(
    lowering: &mut Lowering<'_>,
    sources: impl Iterator<Item = &'ast TypedExpr>,
) -> Result<Vec<Code>, Error> {
    sources.map(|source| expression(lowering, source)).collect()
}

fn application(
    lowering: &mut Lowering<'_>,
    callee: &TypedExpr,
    arguments: &[CallArg<TypedExpr>],
) -> Result<Code, Error> {
    let callee = expression(lowering, callee)?;
    let values = arguments.iter().map(|argument| &argument.value);
    let args = expressions(lowering, values)?;
    let code = invoke(callee, args);
    Ok(code)
}

fn assign(lowering: &mut Lowering<'_>, name: &EcoString, value: &TypedExpr) -> Result<Code, Error> {
    let start = value.location().start;
    let value = expression(lowering, value)?;
    let slot = bind(&mut lowering.scope, name);
    let target = Pattern::Bind(slot);
    let value = Box::new(value);
    let code = Code::Let(target, value, start);
    Ok(code)
}

fn closure(
    lowering: &mut Lowering<'_>,
    start: u32,
    parameters: &[gleam_core::ast::TypedArg],
    body: &[TypedStatement],
) -> Result<Code, Error> {
    let mut scope = Scope::default();
    let mut captures = Vec::new();
    for (name, slot) in &lowering.scope.names {
        bind(&mut scope, name);
        captures.push(*slot);
    }
    for argument in parameters {
        parameter(&mut scope, &argument.names);
    }
    let outer = std::mem::replace(&mut lowering.scope, scope);
    let body = statements(lowering, body)?;
    let inner = std::mem::replace(&mut lowering.scope, outer);
    let function = Function {
        body,
        slots: inner.slots,
        entry: false,
        module: lowering.module.clone(),
        start,
    };
    let function = Rc::new(function);
    let code = Code::Function(function, captures);
    Ok(code)
}

fn selected(
    lowering: &mut Lowering<'_>,
    module: &str,
    chosen: &ModuleValueConstructor,
) -> Result<Code, Error> {
    match chosen {
        ModuleValueConstructor::Constant { literal, .. } => constant_code(lowering.linker, literal),
        ModuleValueConstructor::Fn { module, name, .. } => {
            let result = global(module, name);
            Ok(result)
        }
        ModuleValueConstructor::Record { name, .. } => {
            let value = constructor(lowering.linker, module, name);
            let code = Code::Constant(value);
            Ok(code)
        }
    }
}

fn expression(lowering: &mut Lowering<'_>, source: &TypedExpr) -> Result<Code, Error> {
    let start = source.location().start;
    let code = raw(lowering, source, start)?;
    let code = Box::new(code);
    let located = Code::Located(start, code);
    Ok(located)
}

fn raw(lowering: &mut Lowering<'_>, source: &TypedExpr, start: u32) -> Result<Code, Error> {
    match source {
        TypedExpr::BinOp {
            left,
            operator: binary,
            right,
            ..
        } => {
            let sides = [expression(lowering, left)?, expression(lowering, right)?];
            let sides = Box::new(sides);
            let code = Code::Binary(*binary, sides);
            Ok(code)
        }
        TypedExpr::Block {
            statements: body, ..
        } => statements(lowering, body),
        TypedExpr::Call { arguments, fun, .. } => application(lowering, fun, arguments),
        TypedExpr::Case {
            clauses, subjects, ..
        } => {
            let items = subjects.iter();
            let subjects = expressions(lowering, items)?;
            let arms = clauses
                .iter()
                .map(|clause| arm(lowering, clause))
                .collect::<Result<_, _>>()?;
            let result = Code::Case(subjects, arms);
            Ok(result)
        }
        TypedExpr::Float { float_value, .. } => {
            let number = float_value.value();
            let value = Value::Float(number);
            let code = Code::Constant(value);
            Ok(code)
        }
        TypedExpr::Fn {
            arguments, body, ..
        } => closure(lowering, start, arguments, body),
        TypedExpr::Int { int_value, .. } => integer(int_value, start)
            .map(Value::Integer)
            .map(Code::Constant),
        TypedExpr::List { elements, tail, .. } => {
            let items = elements.iter();
            let elements = expressions(lowering, items)?;
            let rest = tail
                .as_deref()
                .map(|tail| expression(lowering, tail))
                .transpose()?;
            let rest = rest.map(Box::new);
            let code = Code::List(elements, rest);
            Ok(code)
        }
        TypedExpr::ModuleSelect {
            constructor,
            module_name,
            ..
        } => selected(lowering, module_name, constructor),
        TypedExpr::NegateBool { value, .. } => {
            expression(lowering, value).map(Box::new).map(Code::Not)
        }
        TypedExpr::NegateInt { value, .. } => {
            expression(lowering, value).map(Box::new).map(Code::Negate)
        }
        TypedExpr::Panic { message: given, .. } => {
            let given = given.as_deref();
            let text = message(lowering, given, "the code panicked")?;
            let text = Box::new(text);
            let code = Code::Fail(text, start);
            Ok(code)
        }
        TypedExpr::Pipeline {
            assignments,
            finally,
            first_value,
            ..
        } => {
            let floor = lowering.scope.names.len();
            let steps = assignments.iter().map(|(step, _)| step);
            let mut codes = Vec::new();
            for step in std::iter::once(first_value).chain(steps) {
                let code = assign(lowering, &step.name, &step.value)?;
                codes.push(code);
            }
            let code = expression(lowering, finally)?;
            codes.push(code);
            lowering.scope.names.truncate(floor);
            let result = Code::Block(codes);
            Ok(result)
        }
        TypedExpr::PositionalAccess { index, record, .. }
        | TypedExpr::RecordAccess { index, record, .. }
        | TypedExpr::TupleIndex {
            index,
            tuple: record,
            ..
        } => {
            let record = expression(lowering, record)?;
            let record = Box::new(record);
            let code = Code::Field(record, *index as usize);
            Ok(code)
        }
        TypedExpr::RecordUpdate {
            arguments,
            constructor,
            updated_record,
            updated_record_assigned_name,
            ..
        } => {
            let floor = lowering.scope.names.len();
            let mut codes = Vec::new();
            if let Some(name) = updated_record_assigned_name {
                let code = assign(lowering, name, updated_record)?;
                codes.push(code);
            }
            let code = application(lowering, constructor, arguments)?;
            codes.push(code);
            lowering.scope.names.truncate(floor);
            let result = Code::Block(codes);
            Ok(result)
        }
        TypedExpr::String { value, .. } => {
            unescaped(value, start).map(Value::Text).map(Code::Constant)
        }
        TypedExpr::Todo { message: given, .. } => {
            let given = given.as_deref();
            let text = message(lowering, given, "this code is not written yet")?;
            let text = Box::new(text);
            let code = Code::Fail(text, start);
            Ok(code)
        }
        TypedExpr::Tuple { elements, .. } => {
            let items = elements.iter();
            expressions(lowering, items).map(Code::Tuple)
        }
        TypedExpr::Var {
            constructor, name, ..
        } => {
            let scope = Some(&lowering.scope);
            variable(lowering.linker, scope, constructor, name, start)
        }
        TypedExpr::BitArray { .. } | TypedExpr::Echo { .. } | TypedExpr::Invalid { .. } => {
            let result = fault("this expression is not supported", start);
            Err(result)
        }
    }
}
