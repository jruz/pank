use ecow::EcoString;
use gleam_core::ast::BinOp as Operator;
use std::{collections::HashMap, rc::Rc};
pub type Name = (EcoString, EcoString);
pub type Program = HashMap<Name, Rc<Function>>;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub enum Value {
    Boolean(bool),
    Constructor(Rc<Shape>),
    Float(f64),
    Function(Rc<Closure>),
    Integer(i64),
    List(List),
    Nil,
    Record(Rc<Record>),
    Text(Rc<str>),
    Tuple(Rc<[Value]>),
    ContainsIgnoreCase,
    Split,
    Bytes,
}

pub type List = Option<Rc<Cell>>;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Cell {
    head: Value,
    tail: List,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Shape {
    pub index: usize,
    pub arity: usize,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Record {
    pub fields: Box<[Value]>,
    pub shape: Rc<Shape>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Function {
    pub body: Code,
    pub slots: usize,
    pub module: EcoString,
    pub entry: bool,
    pub start: u32,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Closure {
    captured: Vec<Value>,
    function: Rc<Function>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub enum Pattern {
    Any,
    As(usize, Box<Pattern>),
    Bind(usize),
    Boolean(bool),
    Float(f64),
    Integer(i64),
    List(Vec<Pattern>, Option<Box<Pattern>>),
    Prefix(Rc<str>, Option<usize>, Option<usize>),
    Record(usize, Vec<Pattern>),
    Text(Rc<str>),
    Tuple(Vec<Pattern>),
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Arm {
    pub alternatives: Vec<Vec<Pattern>>,
    pub guard: Option<Code>,
    pub then: Code,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub enum Code {
    Binary(Operator, Box<[Code; 2]>),
    Block(Vec<Code>),
    Call(Box<Code>, Vec<Code>),
    Case(Vec<Code>, Vec<Arm>),
    Constant(Value),
    Fail(Box<Code>, u32),
    Field(Box<Code>, usize),
    Function(Rc<Function>, Vec<usize>),
    Global(Name),
    Located(u32, Box<Code>),
    Let(Pattern, Box<Code>, u32),
    List(Vec<Code>, Option<Box<Code>>),
    Local(usize),
    Negate(Box<Code>),
    Not(Box<Code>),
    Tuple(Vec<Code>),
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct Error {
    pub module: Option<EcoString>,
    pub message: String,
    pub start: u32,
}

pub fn in_module(mut error: Error, module: &EcoString) -> Error {
    error.module.get_or_insert_with(|| module.clone());
    error
}

type Outcome = Result<Value, Error>;
pub fn fault(message: impl Into<String>, start: u32) -> Error {
    Error {
        message: message.into(),
        start,
        module: None,
    }
}

const DEPTH: u32 = 1024;
const STEPS: u32 = 10_000_000;

enum Flow {
    Done(Value),
    Enter(Rc<Closure>, Vec<Value>),
}

struct Budget<'a> {
    program: &'a Program,
    steps: u32,
    depth: u32,
    start: u32,
}

pub fn evaluate(program: &Program, entry: &Function, mut frame: Vec<Value>) -> Outcome {
    let mut budget = Budget {
        program,
        steps: STEPS,
        depth: 0,
        start: entry.start,
    };
    frame.resize(entry.slots, Value::Nil);
    run(&mut budget, &entry.body, &mut frame).map_err(|error| in_module(error, &entry.module))
}

pub fn variant<const N: usize>(index: usize, fields: [Value; N]) -> Value {
    let shape = Rc::new(Shape { index, arity: N });
    let fields = Box::new(fields);
    let record = Rc::new(Record { fields, shape });
    Value::Record(record)
}

pub fn list(values: impl DoubleEndedIterator<Item = Value>, tail: List) -> Value {
    let cells = values.rev().fold(tail, |tail, head| {
        let cell = Rc::new(Cell { head, tail });
        Some(cell)
    });
    Value::List(cells)
}

pub fn items(list: &List) -> impl Iterator<Item = &Value> {
    let first = list.as_deref();
    std::iter::successors(first, |cell| cell.tail.as_deref()).map(|cell| &cell.head)
}

fn equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Boolean(one), Value::Boolean(two)) => one == two,
        (Value::Float(one), Value::Float(two)) => one == two,
        (Value::Integer(one), Value::Integer(two)) => one == two,
        (Value::Text(one), Value::Text(two)) => one == two,
        (Value::Nil, Value::Nil) => true,
        (Value::List(one), Value::List(two)) => {
            let right = items(two);
            items(one).count() == items(two).count()
                && items(one).zip(right).all(|(a, b)| equal(a, b))
        }
        (Value::Record(one), Value::Record(two)) => {
            one.shape.index == two.shape.index && all_equal(&one.fields, &two.fields)
        }
        (Value::Tuple(one), Value::Tuple(two)) => all_equal(one, two),
        _ => false,
    }
}

fn all_equal(left: &[Value], right: &[Value]) -> bool {
    left.iter().zip(right).all(|(one, two)| equal(one, two))
}

fn bind(frame: &mut [Value], slot: usize, value: &Value) -> bool {
    frame[slot] = value.clone();
    true
}

fn matches(pattern: &Pattern, value: &Value, frame: &mut [Value]) -> bool {
    match (pattern, value) {
        (Pattern::Any, _) => true,
        (Pattern::As(slot, inner), _) => matches(inner, value, frame) && bind(frame, *slot, value),
        (Pattern::Bind(slot), _) => bind(frame, *slot, value),
        (Pattern::Boolean(wanted), Value::Boolean(flag)) => wanted == flag,
        (Pattern::Float(wanted), Value::Float(number)) => wanted == number,
        (Pattern::Integer(wanted), Value::Integer(number)) => wanted == number,
        (Pattern::List(patterns, rest), Value::List(cells)) => {
            let rest = rest.as_deref();
            sequence(patterns, rest, cells, frame)
        }
        (Pattern::Prefix(prefix, left, right), Value::Text(text)) => {
            let Some(rest) = text.strip_prefix(&**prefix) else {
                return false;
            };
            if let Some(slot) = left {
                let text = prefix.clone();
                frame[*slot] = Value::Text(text);
            }
            if let Some(slot) = right {
                let suffix = rest.into();
                frame[*slot] = Value::Text(suffix);
            }
            true
        }
        (Pattern::Record(index, patterns), Value::Record(record)) => {
            *index == record.shape.index && every(patterns, &record.fields, frame)
        }
        (Pattern::Text(wanted), Value::Text(text)) => wanted == text,
        (Pattern::Tuple(patterns), Value::Tuple(values)) => every(patterns, values, frame),
        _ => false,
    }
}

fn every(patterns: &[Pattern], values: &[Value], frame: &mut [Value]) -> bool {
    patterns
        .iter()
        .zip(values)
        .all(|(pattern, value)| matches(pattern, value, frame))
}

fn sequence(
    patterns: &[Pattern],
    rest: Option<&Pattern>,
    cells: &List,
    frame: &mut [Value],
) -> bool {
    let mut remaining = cells;
    for pattern in patterns {
        let Some(cell) = remaining else {
            return false;
        };
        if !matches(pattern, &cell.head, frame) {
            return false;
        }
        remaining = &cell.tail;
    }
    match rest {
        Some(pattern) => {
            let tail = remaining.clone();
            let value = Value::List(tail);
            matches(pattern, &value, frame)
        }
        None => remaining.is_none(),
    }
}

fn truth(value: &Value) -> bool {
    matches!(value, Value::Boolean(true))
}

fn floats(operator: &Operator, left: f64, right: f64) -> Value {
    match operator {
        Operator::AddFloat => Value::Float(left + right),
        Operator::DivFloat if right == 0.0 => Value::Float(0.0),
        Operator::DivFloat => Value::Float(left / right),
        Operator::GtFloat => Value::Boolean(left > right),
        Operator::GtEqFloat => Value::Boolean(left >= right),
        Operator::LtFloat => Value::Boolean(left < right),
        Operator::LtEqFloat => Value::Boolean(left <= right),
        Operator::MultFloat => Value::Float(left * right),
        _ => Value::Float(left - right),
    }
}

fn integers(operator: &Operator, left: i64, right: i64, start: u32) -> Outcome {
    let number = match operator {
        Operator::AddInt => left.checked_add(right),
        Operator::DivInt | Operator::RemainderInt if right == 0 => Some(0),
        Operator::DivInt => left.checked_div(right),
        Operator::RemainderInt => left.checked_rem(right),
        Operator::MultInt => left.checked_mul(right),
        Operator::SubInt => left.checked_sub(right),
        Operator::GtInt => {
            let result = Value::Boolean(left > right);
            return Ok(result);
        }
        Operator::GtEqInt => {
            let result = Value::Boolean(left >= right);
            return Ok(result);
        }
        Operator::LtInt => {
            let result = Value::Boolean(left < right);
            return Ok(result);
        }
        Operator::LtEqInt => {
            let result = Value::Boolean(left <= right);
            return Ok(result);
        }
        _ => {
            let result = fault("Expected integer operator", start);
            return Err(result);
        }
    };
    number
        .map(Value::Integer)
        .ok_or_else(|| fault("Integer overflow", start))
}

fn binary(
    budget: &mut Budget<'_>,
    operator: &Operator,
    sides: &[Code; 2],
    frame: &mut Vec<Value>,
) -> Outcome {
    let start = budget.start;
    let [left, right] = sides;
    let first = run(budget, left, frame)?;
    let second = run(budget, right, frame)?;
    Ok(match (operator, &first, &second) {
        (Operator::Eq, _, _) => {
            let same = equal(&first, &second);
            Value::Boolean(same)
        }
        (Operator::NotEq, _, _) => {
            let same = equal(&first, &second);
            Value::Boolean(!same)
        }
        (_, Value::Float(one), Value::Float(two)) => floats(operator, *one, *two),
        (_, Value::Integer(one), Value::Integer(two)) => integers(operator, *one, *two, start)?,
        (_, Value::Text(one), Value::Text(two)) if one.len() + two.len() <= 1_048_576 => {
            let text = [&**one, &**two].concat().into();
            Value::Text(text)
        }
        _ => {
            let result = fault("Invalid operands or string exceeds 1 MiB", start);
            return Err(result);
        }
    })
}

fn record(shape: &Rc<Shape>, fields: Vec<Value>) -> Value {
    let record = Rc::new(Record {
        fields: fields.into(),
        shape: shape.clone(),
    });
    Value::Record(record)
}

fn enter(budget: &mut Budget<'_>, closure: &Closure, arguments: Vec<Value>) -> Result<Flow, Error> {
    let function = &closure.function;
    let mut frame = Vec::with_capacity(function.slots);
    frame.extend_from_slice(&closure.captured);
    frame.extend(arguments);
    frame.resize(function.slots, Value::Nil);
    advance(budget, &function.body, &mut frame).map_err(|error| in_module(error, &function.module))
}

fn call(budget: &Budget<'_>, callee: Value, arguments: Vec<Value>) -> Result<Flow, Error> {
    match callee {
        Value::Split => {
            let [Value::Text(text), Value::Text(separator)] = arguments.as_slice() else {
                let error = fault("Expected two strings", budget.start);
                return Err(error);
            };
            let parts: Vec<_> = if separator.is_empty() {
                text.chars()
                    .map(|c| {
                        let data = c.to_string().into();
                        Value::Text(data)
                    })
                    .collect()
            } else {
                let delimiter: &str = separator;
                text.split(delimiter)
                    .map(|part| {
                        let data = part.into();
                        Value::Text(data)
                    })
                    .collect()
            };
            let iter = parts.into_iter();
            let result = list(iter, None);
            {
                let done = Flow::Done(result);
                Ok(done)
            }
        }
        Value::Bytes => {
            let [Value::Text(text)] = arguments.as_slice() else {
                let error = fault("Expected a string", budget.start);
                return Err(error);
            };
            let bytes = text.len();
            let size = i64::try_from(bytes).map_err(|error| {
                let reason = error.to_string();
                fault(reason, budget.start)
            })?;
            let result = Value::Integer(size);
            {
                let done = Flow::Done(result);
                Ok(done)
            }
        }
        Value::ContainsIgnoreCase => {
            let [Value::Text(text), Value::Text(query)] = arguments.as_slice() else {
                let error = fault("Expected two strings", budget.start);
                return Err(error);
            };
            let search = query.to_lowercase();
            let found = text.to_lowercase().contains(&search);
            let result = Value::Boolean(found);
            let done = Flow::Done(result);
            Ok(done)
        }
        Value::Constructor(shape) => {
            let result = record(&shape, arguments);
            let done = Flow::Done(result);
            Ok(done)
        }
        Value::Function(closure) => {
            let next = Flow::Enter(closure, arguments);
            Ok(next)
        }
        _ => {
            let result = fault("Expected a function", budget.start);
            Err(result)
        }
    }
}

fn all(
    budget: &mut Budget<'_>,
    codes: &[Code],
    frame: &mut Vec<Value>,
) -> Result<Vec<Value>, Error> {
    codes.iter().map(|code| run(budget, code, frame)).collect()
}

fn select<'code>(
    budget: &mut Budget<'_>,
    subjects: &[Code],
    arms: &'code [Arm],
    frame: &mut Vec<Value>,
) -> Result<&'code Code, Error> {
    let values = all(budget, subjects, frame)?;
    for arm in arms {
        for patterns in &arm.alternatives {
            if !every(patterns, &values, frame) {
                continue;
            }
            if let Some(guard) = &arm.guard {
                let condition = run(budget, guard, frame)?;
                if !truth(&condition) {
                    continue;
                }
            }

            return Ok(&arm.then);
        }
    }
    let error = fault("No case matched", budget.start);
    Err(error)
}

fn run(budget: &mut Budget<'_>, code: &Code, frame: &mut Vec<Value>) -> Outcome {
    if budget.depth >= DEPTH {
        let result = fault(
            "Recursion limit exceeded: use a tail call with an accumulator",
            budget.start,
        );
        return Err(result);
    }
    let outer = budget.start;
    budget.depth += 1;
    let result = settle(budget, code, frame);
    budget.depth -= 1;
    budget.start = outer;
    result
}

fn settle(budget: &mut Budget<'_>, code: &Code, frame: &mut Vec<Value>) -> Outcome {
    let mut flow = advance(budget, code, frame)?;
    loop {
        match flow {
            Flow::Done(value) => return Ok(value),
            Flow::Enter(closure, arguments) => flow = enter(budget, &closure, arguments)?,
        }
    }
}

fn advance(
    budget: &mut Budget<'_>,
    mut code: &Code,
    frame: &mut Vec<Value>,
) -> Result<Flow, Error> {
    loop {
        if budget.steps == 0 {
            let result = fault("Evaluation limit exceeded", budget.start);
            return Err(result);
        }
        budget.steps -= 1;
        code = match code {
            Code::Located(start, inner) => {
                budget.start = *start;
                inner
            }
            Code::Binary(operator @ (Operator::And | Operator::Or), sides) => {
                let [left, right] = &**sides;
                let first = run(budget, left, frame)?;
                if truth(&first) == matches!(operator, Operator::Or) {
                    let done = Flow::Done(first);
                    return Ok(done);
                }
                right
            }
            Code::Block(codes) => {
                let Some((last, codes)) = codes.split_last() else {
                    let done = Flow::Done(Value::Nil);
                    return Ok(done);
                };
                for code in codes {
                    run(budget, code, frame)?;
                }
                last
            }
            Code::Call(callee, codes) => {
                let function = run(budget, callee, frame)?;
                let arguments = all(budget, codes, frame)?;
                return call(budget, function, arguments);
            }
            Code::Case(subjects, arms) => select(budget, subjects, arms, frame)?,
            _ => return step(budget, code, frame).map(Flow::Done),
        };
    }
}

fn step(budget: &mut Budget<'_>, code: &Code, frame: &mut Vec<Value>) -> Outcome {
    match code {
        Code::Located(..) | Code::Block(_) | Code::Call(..) | Code::Case(..) => {
            run(budget, code, frame)
        }
        Code::Binary(operator, sides) => binary(budget, operator, sides, frame),
        Code::Constant(value) => {
            let result = value.clone();
            Ok(result)
        }
        Code::Fail(message, start) => {
            let message = match run(budget, message, frame)? {
                Value::Text(text) => text.to_string(),
                _ => "the code stopped here".to_owned(),
            };
            let result = fault(message, *start);
            Err(result)
        }
        Code::Field(target, index) => match run(budget, target, frame)? {
            Value::Record(record) => {
                let result = record.fields[*index].clone();
                Ok(result)
            }
            Value::Tuple(values) => {
                let result = values[*index].clone();
                Ok(result)
            }
            _ => {
                let error = fault("Expected a record or tuple", budget.start);
                Err(error)
            }
        },
        Code::Function(function, captures) => {
            let captured = captures.iter().map(|slot| frame[*slot].clone()).collect();
            closure(function, captured)
        }
        Code::Global(name) => {
            let captured = Vec::new();
            closure(&budget.program[name], captured)
        }

        Code::Let(pattern, code, start) => {
            let value = run(budget, code, frame)?;
            if matches(pattern, &value, frame) {
                return Ok(value);
            }
            let result = fault("the pattern did not match", *start);
            Err(result)
        }
        Code::List(codes, rest) => {
            let values = all(budget, codes, frame)?;
            let tail = match rest {
                Some(code) => run(budget, code, frame)?,
                None => Value::List(None),
            };
            let Value::List(tail) = tail else {
                {
                    let error = fault("Expected lists as tails", budget.start);
                    return Err(error);
                }
            };
            let values = values.into_iter();
            let list = list(values, tail);
            Ok(list)
        }
        Code::Local(slot) => {
            let result = frame[*slot].clone();
            Ok(result)
        }
        Code::Negate(code) => match run(budget, code, frame)? {
            Value::Integer(number) => number
                .checked_neg()
                .map(Value::Integer)
                .ok_or_else(|| fault("Integer overflow", budget.start)),
            _ => {
                let error = fault("Expected an integer", budget.start);
                Err(error)
            }
        },
        Code::Not(code) => {
            let inner = run(budget, code, frame)?;
            let result = !truth(&inner);
            let value = Value::Boolean(result);
            Ok(value)
        }
        Code::Tuple(codes) => {
            let values = all(budget, codes, frame)?.into();
            let tuple = Value::Tuple(values);
            Ok(tuple)
        }
    }
}

fn closure(function: &Rc<Function>, captured: Vec<Value>) -> Outcome {
    let closure = Rc::new(Closure {
        captured,
        function: function.clone(),
    });
    let value = Value::Function(closure);
    Ok(value)
}
