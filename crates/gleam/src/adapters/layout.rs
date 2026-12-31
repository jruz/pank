use crate::{
    boundary::{self, count},
    primitives::{self, Module},
    run::{self, Value},
    schema,
};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU16;

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Viewport {
    Initial,
    Resized(Size),
}
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Size {
    pub width: u16,
    pub height: u16,
}
#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Height {
    Auto,
    Fill,
    Limit(NonZeroU16),
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Block {
    pub name: String,
    pub height: Height,
    pub gap: u16,
    pub visible: bool,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Layout {
    pub conversation: u8,
    pub input: u8,
    pub margin: u8,
    pub blocks: Vec<Block>,
}

const SOURCE: &str = include_str!("../../../../extensions/src/pank/layout.gleam");
const ENTRY: &str = "import pank/scenario
import pank/sample_layout
import layout
import pank/layout as l
pub fn render(size:l.Viewport) -> l.Layout {layout.render(size)}
pub fn scenarios(_: Nil) -> List(scenario.Scenario(l.Viewport)) { sample_layout.layout() }";
pub fn modules(source: &str) -> Vec<Module> {
    vec![
        primitives::module("pank/layout", SOURCE),
        primitives::module(
            "pank/scenario",
            include_str!("../../../../extensions/src/pank/scenario.gleam"),
        ),
        primitives::module(
            "pank/sample_layout",
            include_str!("../../../../extensions/src/pank/sample_layout.gleam"),
        ),
        primitives::module("layout", source),
        primitives::module("pank_entry", ENTRY),
    ]
}

const SIZE: [schema::Field<Size>; 2] = [
    ("width: Int", |s| count(s.width)),
    ("height: Int", |s| count(s.height)),
];
pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::record(module, "Size", SIZE)?;
    schema::variants(
        module,
        "Viewport",
        &[("Initial", &[]), ("Resized", &["Size"])],
    )?;
    schema::variants(
        module,
        "Height",
        &[("Auto", &[]), ("Fill", &[]), ("Limit", &["Int"])],
    )?;
    schema::variants(
        module,
        "Block",
        &[(
            "Block",
            &[
                "name: String",
                "height: Height",
                "gap: Int",
                "visible: Bool",
            ],
        )],
    )?;
    schema::variants(
        module,
        "Layout",
        &[(
            "Layout",
            &[
                "conversation_gap: Int",
                "input_padding: Int",
                "panel_margin: Int",
                "blocks: List(Block)",
            ],
        )],
    )
}

fn height(value: &run::Record) -> Result<Height, String> {
    match (value.shape.index, value.fields.as_ref()) {
        (0, []) => Ok(Height::Auto),
        (1, []) => Ok(Height::Fill),
        (2, [Value::Integer(n)]) => {
            let rows = u16::try_from(*n).map_err(|error| error.to_string())?;
            let limit = NonZeroU16::try_from(rows).map_err(|error| error.to_string())?;
            let height = Height::Limit(limit);
            Ok(height)
        }
        _ => {
            let reason = "Expected a block height".into();
            Err(reason)
        }
    }
}
fn block(item: &Value) -> Result<Block, String> {
    let Value::Record(r) = item else {
        return {
            let reason = "Expected a block".into();
            Err(reason)
        };
    };
    let [
        Value::Text(name),
        Value::Record(size),
        Value::Integer(gap),
        Value::Boolean(visible),
    ] = r.fields.as_ref()
    else {
        return {
            let reason = "Invalid block".into();
            Err(reason)
        };
    };
    let height = height(size)?;
    if name.as_ref() == "conversation" && !matches!(height, Height::Fill) {
        return {
            let reason = "conversation requires fill height".into();
            Err(reason)
        };
    }
    Ok(Block {
        name: name.to_string(),
        height,
        gap: u16::try_from(*gap).map_err(|e| e.to_string())?,
        visible: *visible,
    })
}
fn spacing(value: i64) -> Result<u8, String> {
    u8::try_from(value).map_err(|error| format!("Invalid spacing: {value}: {error}"))
}
pub(super) fn render(
    program: &run::Program,
    modules: &[Module],
    viewport: Viewport,
) -> Result<Option<Layout>, String> {
    let input = match viewport {
        Viewport::Initial => boundary::variant(0, []),
        Viewport::Resized(size) => {
            let value = schema::encode(&size, SIZE);
            boundary::variant(1, [value])
        }
    };
    snapshot(program, modules, input)
}

pub(super) fn dimensions(input: &Value) -> Result<Size, String> {
    let Value::Record(viewport) = input else {
        let reason = "Expected a viewport".into();
        return Err(reason);
    };
    let [Value::Record(size)] = viewport.fields.as_ref() else {
        let reason = "A layout scenario needs viewport dimensions".into();
        return Err(reason);
    };
    let [Value::Integer(width), Value::Integer(height)] = size.fields.as_ref() else {
        let reason = "Invalid layout dimensions".into();
        return Err(reason);
    };
    let dimension = |value: i64| -> Result<u16, String> {
        match u16::try_from(value) {
            Ok(n) if n > 0 => Ok(n),
            _ => {
                let reason = format!("Invalid layout dimension: {value}");
                Err(reason)
            }
        }
    };
    Ok(Size {
        width: dimension(*width)?,
        height: dimension(*height)?,
    })
}

pub(super) fn snapshot(
    program: &run::Program,
    modules: &[Module],
    input: Value,
) -> Result<Option<Layout>, String> {
    let Value::Record(r) = boundary::enter(program, modules, "render", input)? else {
        return {
            let reason = "Expected a layout".into();
            Err(reason)
        };
    };
    let [
        Value::Integer(gap),
        Value::Integer(padding),
        Value::Integer(margin),
        Value::List(items),
    ] = r.fields.as_ref()
    else {
        return {
            let reason = "Invalid layout".into();
            Err(reason)
        };
    };
    let blocks = run::items(items)
        .map(block)
        .collect::<Result<Vec<_>, _>>()?;
    let mut names = std::collections::BTreeSet::new();
    for b in &blocks {
        let name = &b.name;
        if name.is_empty()
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            || !names.insert(name)
        {
            return Err(format!("Invalid or repeated block name: {name}"));
        }
    }
    if blocks
        .iter()
        .filter(|b| b.visible && matches!(b.height, Height::Fill))
        .count()
        != 1
    {
        return {
            let reason = "Expected exactly one visible fill block".into();
            Err(reason)
        };
    }
    let layout = Layout {
        conversation: spacing(*gap)?,
        input: spacing(*padding)?,
        margin: spacing(*margin)?,
        blocks,
    };
    let result = Some(layout);
    Ok(result)
}
