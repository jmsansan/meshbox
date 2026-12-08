//! Derived models (#20): `model NAME = SOURCE:modifier:modifier`, and the same with
//! `voxels`, a model made from another by modifiers applied from left to right. The
//! source may be `grid:NAME:extrude(D)` or `grid:NAME:lathe(N)` (#21).

use super::grid::{Make, make_step};
use super::lex::{Node, Token};
use super::shapes::{MAX_SCALE, MIN_SCALE};
use super::{
    Def, MAX_EXACT_SIDE, MAX_ORIGIN, MAX_UNIT, MIN_UNIT, Parsed, Parser, check_name, decimal,
    no_children, palette_key,
};
use std::borrow::Cow;

use crate::palette::Palette;
use crate::primitive::{Place, ShapeModel, mapped_box};
use crate::transform::Transform;
use crate::voxel::VoxelModel;
use crate::{Error, ErrorCode, Limits};

/// The most modifiers in one derivation.
const MAX_MODIFIERS: usize = 16;

/// The most parts that derived models of primitives may copy in one document, so
/// that chains of copies stay small in memory.
pub(crate) const MAX_DERIVED_PARTS: usize = 1 << 18;

/// The modifiers' names, without their arguments.
const MODIFIER_NAMES: &[&str] = &[
    "flip_x", "flip_y", "flip_z", "rotate_x", "rotate_y", "rotate_z", "scale", "offset", "recolor",
    "swap", "hollow", "pad", "crop", "outline", "extrude", "lathe",
];

const MODIFIERS: &str = "`flip_x`, `flip_y`, `flip_z`, `rotate_x(90)`, `rotate_y(90)`, \
`rotate_z(90)`, `scale(n)`, `offset(x,y,z)`, `recolor(PALETTE)`, `swap(a,b)`, `hollow`, \
`pad(n)`, `crop` or `outline(KEY)`";

/// A derived model as written.
pub(crate) struct DerivedDef<'a> {
    pub name: Token<'a>,
    /// Written with `voxels`: the source must be a voxel model.
    pub voxels: bool,
    pub source: Token<'a>,
    /// For a source `grid:NAME:step`, the step and its token; `source` is then the
    /// grid's name.
    pub grid: Option<(Token<'a>, Make)>,
    /// Each modifier with the token of its whole text.
    pub modifiers: Vec<(Token<'a>, Modifier<'a>)>,
}

/// A modifier and its arguments.
pub(crate) enum Modifier<'a> {
    Flip(usize),
    Rotate(usize, i32),
    Scale(f32),
    Offset([f32; 3]),
    Recolor(Token<'a>),
    Swap((char, Token<'a>), (char, Token<'a>)),
    Hollow,
    Pad(u32),
    Crop,
    Outline(char, Token<'a>),
}

impl Modifier<'_> {
    fn voxels_only(&self) -> Option<&'static str> {
        match self {
            Modifier::Hollow => Some("hollow"),
            Modifier::Pad(_) => Some("pad"),
            Modifier::Crop => Some("crop"),
            Modifier::Outline(..) => Some("outline"),
            _ => None,
        }
    }
}

/// Splits `text` at the `:` outside parentheses, with each piece's offset in
/// characters.
fn pieces(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let (mut depth, mut start, mut start_chars) = (0usize, 0usize, 0usize);
    for (chars, (i, c)) in text.char_indices().enumerate() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ':' if depth == 0 => {
                out.push((start_chars, &text[start..i]));
                start = i + 1;
                start_chars = chars + 1;
            }
            _ => {}
        }
    }
    out.push((start_chars, &text[start..]));
    out
}

/// A modifier written as `NAME` or `NAME(ARGS)`.
fn modifier(token: Token) -> Parsed<Modifier> {
    let (name, args) = match token.text.split_once('(') {
        Some((name, rest)) => {
            let Some(inner) = rest.strip_suffix(')') else {
                return Err(token.error(
                    ErrorCode::Syntax,
                    format!("Expected `)` to close modifier `{}`", token.text),
                ));
            };
            let base = name.chars().count() + 1;
            let mut args = Vec::new();
            let mut offset = base;
            for part in inner.split(',') {
                let lead = part.chars().take_while(|c| c.is_whitespace()).count();
                let trimmed = part.trim();
                args.push(Token {
                    text: trimmed,
                    pos: token.at(offset + lead),
                });
                offset += part.chars().count() + 1;
            }
            (name, Some(args))
        }
        None => (token.text, None),
    };
    let usage = |example: &str| {
        token.error(
            ErrorCode::Syntax,
            format!("Expected `{example}`, not `{}`", token.text),
        )
    };
    let axis = |suffix: &str| match suffix {
        "x" => Some(0),
        "y" => Some(1),
        "z" => Some(2),
        _ => None,
    };
    let one = |example: &str| -> Parsed<Token> {
        match args.as_deref() {
            Some([arg]) if !arg.text.is_empty() => Ok(*arg),
            _ => Err(usage(example)),
        }
    };
    let none = |modifier: Modifier<'static>| -> Parsed<Modifier<'static>> {
        match args {
            None => Ok(modifier),
            Some(_) => Err(token.error(ErrorCode::Syntax, format!("`{name}` takes no arguments"))),
        }
    };
    let key = |t: Token| -> Parsed<char> {
        if t.text == "." {
            return Err(t.error(ErrorCode::InvalidArgument, "`.` is empty space, not a key"));
        }
        palette_key(t)
    };
    if let Some(a) = name.strip_prefix("flip_").and_then(axis) {
        return none(Modifier::Flip(a));
    }
    if let Some(a) = name.strip_prefix("rotate_").and_then(axis) {
        let arg = one(&format!("{name}(90)"))?;
        return match arg.text {
            "90" => Ok(Modifier::Rotate(a, 90)),
            "180" => Ok(Modifier::Rotate(a, 180)),
            "270" => Ok(Modifier::Rotate(a, 270)),
            other => Err(arg.error(
                ErrorCode::InvalidArgument,
                format!("A model turns by 90, 180 or 270 degrees, not `{other}`"),
            )),
        };
    }
    match name {
        "scale" => {
            let arg = one("scale(2)")?;
            match decimal(arg.text) {
                Some(v) if (MIN_SCALE..=MAX_SCALE).contains(&v) => Ok(Modifier::Scale(v)),
                Some(_) => Err(arg.error(
                    ErrorCode::InvalidArgument,
                    format!("A scale is 1/1024 to {MAX_SCALE}, not `{}`", arg.text),
                )),
                None => Err(arg.error(
                    ErrorCode::Syntax,
                    format!("Expected a scale such as `scale(2)`, not `{}`", arg.text),
                )),
            }
        }
        "offset" => {
            let Some([x, y, z]) = args.as_deref() else {
                return Err(usage("offset(1,0,0)"));
            };
            let mut out = [0.0; 3];
            for (slot, t) in out.iter_mut().zip([x, y, z]) {
                let v = decimal(t.text).ok_or_else(|| {
                    t.error(
                        ErrorCode::Syntax,
                        format!("Expected a number such as `1` or `-0.5`, not `{}`", t.text),
                    )
                })?;
                if v.abs() > MAX_ORIGIN {
                    return Err(t.error(
                        ErrorCode::InvalidArgument,
                        format!("An offset is within {MAX_ORIGIN} units on each axis"),
                    ));
                }
                *slot = v;
            }
            Ok(Modifier::Offset(out))
        }
        "recolor" => {
            let arg = one("recolor(PALETTE)")?;
            check_name(arg)?;
            Ok(Modifier::Recolor(arg))
        }
        "swap" => {
            let Some([a, b]) = args.as_deref() else {
                return Err(usage("swap(a,b)"));
            };
            let (ka, kb) = (key(*a)?, key(*b)?);
            if ka == kb {
                return Err(b.error(
                    ErrorCode::InvalidArgument,
                    format!("`swap` exchanges two different keys, not `{ka}` with itself"),
                ));
            }
            Ok(Modifier::Swap((ka, *a), (kb, *b)))
        }
        "extrude" | "lathe" => Err(token.error(
            ErrorCode::Syntax,
            format!("`{name}` makes a model from a grid: write `grid:NAME:{name}(N)` first"),
        )),
        "hollow" => none(Modifier::Hollow),
        "crop" => none(Modifier::Crop),
        "pad" => {
            let arg = one("pad(1)")?;
            match arg.text.parse::<u32>() {
                Ok(n) if arg.text.bytes().all(|b| b.is_ascii_digit()) && n >= 1 => {
                    Ok(Modifier::Pad(n.min(MAX_EXACT_SIDE)))
                }
                _ => Err(arg.error(
                    ErrorCode::InvalidArgument,
                    format!(
                        "`pad` takes a whole number of voxels from 1, not `{}`",
                        arg.text
                    ),
                )),
            }
        }
        "outline" => {
            let arg = one("outline(KEY)")?;
            Ok(Modifier::Outline(key(arg)?, arg))
        }
        _ => Err(token.error(
            ErrorCode::Syntax,
            format!("Unknown modifier `{name}`; expected {MODIFIERS}"),
        )),
    }
}

impl<'a> Parser<'a, '_> {
    /// `model NAME = SOURCE:modifier...` or `voxels NAME = SOURCE:modifier...`.
    pub(super) fn derived(&mut self, node: &Node<'a>, voxels: bool) -> Parsed<()> {
        let tokens = &node.line.tokens;
        let name = tokens[1];
        check_name(name)?;
        let example = "such as `chest:recolor(blue)`";
        let chain = *tokens.get(3).ok_or_else(|| {
            tokens[2].end_error(format!("Expected the model to derive from, {example}"))
        })?;
        if let Some(extra) = tokens.get(4) {
            return Err(extra.error(
                ErrorCode::Syntax,
                format!(
                    "Unexpected `{}`; a derivation is one word, {example}",
                    extra.text
                ),
            ));
        }
        no_children(node, "a derived model")?;
        let all = pieces(chain.text);
        // `grid:NAME:step` takes a grid, unless what follows `grid:` is a modifier:
        // then `grid` is a model's name, as any other.
        let base = |text: &str| text.split('(').next().unwrap_or(text).to_owned();
        let names_grid = all
            .get(2)
            .is_some_and(|(_, step)| matches!(base(step).as_str(), "extrude" | "lathe"))
            || all
                .get(1)
                .is_some_and(|(_, next)| !MODIFIER_NAMES.contains(&base(next).as_str()));
        let mut parts = all.into_iter();
        let (_, source) = parts.next().unwrap_or((0, ""));
        let source = Token {
            text: source,
            pos: chain.pos,
        };
        check_name(source)?;
        let (source, grid) = if source.text == "grid" && names_grid {
            let piece =
                |p: Option<(usize, &'a str)>, what: &str| match p {
                    Some((offset, text)) if !text.is_empty() => Ok(Token {
                        text,
                        pos: chain.at(offset),
                    }),
                    _ => Err(chain
                        .end_error(format!("Expected {what}, such as `grid:panel:extrude(2)`"))),
                };
            let name = piece(parts.next(), "the grid's name after `grid:`")?;
            check_name(name)?;
            let step = piece(
                parts.next(),
                "`extrude(DEPTH)` or `lathe(SEGMENTS)` after the grid",
            )?;
            let made = make_step(step, self.limits.max_voxel_side.min(MAX_EXACT_SIDE))?;
            (name, Some((step, made)))
        } else {
            (source, None)
        };
        let mut modifiers = Vec::new();
        for (offset, text) in parts {
            let token = Token {
                text,
                pos: chain.at(offset),
            };
            if text.is_empty() {
                return Err(token.error(
                    ErrorCode::Syntax,
                    format!("Expected a modifier after `:`: {MODIFIERS}"),
                ));
            }
            if modifiers.len() == MAX_MODIFIERS {
                return Err(token.error(
                    ErrorCode::LimitExceeded,
                    format!("A derivation has at most {MAX_MODIFIERS} modifiers"),
                ));
            }
            modifiers.push((token, modifier(token)?));
        }
        self.derived.push(DerivedDef {
            name,
            voxels,
            source,
            grid,
            modifiers,
        });
        self.order.push(Def::Derived(self.derived.len() - 1));
        Ok(())
    }
}

/// A model once resolved, or not.
#[derive(Clone)]
pub(super) enum Built {
    Failed,
    Voxels(VoxelModel),
    Shapes(ShapeModel),
}

/// What applying modifiers needs besides the model.
#[derive(Clone, Copy)]
pub(super) struct Context<'p, 'l> {
    pub palettes: &'p [Palette],
    pub index: &'p std::collections::HashMap<&'p str, usize>,
    pub limits: &'l Limits,
    /// Voxels of the document so far, and parts copied by derived models so far.
    pub voxels: u64,
    pub parts: usize,
}

/// The transform of a flip or a turn.
fn turn(m: &Modifier) -> Option<Transform> {
    match *m {
        Modifier::Flip(axis) => Some(Transform::IDENTITY.mirrored(axis)),
        Modifier::Rotate(axis, degrees) => {
            let mut d = [0; 3];
            d[axis] = degrees;
            Some(Transform::new(d, [1.0; 3]))
        }
        _ => None,
    }
}

fn check_origin(origin: [f32; 3], token: Token) -> Result<(), Error> {
    if origin.iter().any(|c| c.abs() > MAX_ORIGIN) {
        return Err(token.error(
            ErrorCode::InvalidArgument,
            format!(
                "With `{}`, the origin is more than {MAX_ORIGIN} units away",
                token.text
            ),
        ));
    }
    Ok(())
}

fn scaled_unit(unit: f32, n: f32, token: Token) -> Result<f32, Error> {
    let u = unit * n;
    if !(MIN_UNIT..=MAX_UNIT).contains(&u) {
        return Err(token.error(
            ErrorCode::InvalidArgument,
            format!(
                "With `{}`, a unit is {u} meters, outside 1/65536 to {MAX_UNIT}",
                token.text
            ),
        ));
    }
    Ok(u)
}

fn palette_of<'p>(ctx: &Context<'p, '_>, token: Token) -> Result<usize, Error> {
    ctx.index.get(token.text).copied().ok_or_else(|| {
        token.error(
            ErrorCode::UnknownName,
            format!("Unknown palette `{}`", token.text),
        )
    })
}

fn key_in(palette: &Palette, key: char, token: Token) -> Result<usize, Error> {
    palette
        .keys
        .iter()
        .position(|&(k, _)| k == key)
        .ok_or_else(|| super::shapes::unknown_key(token, &palette.name))
}

/// Applies `def`'s modifiers to `model`, the resolved source, from left to right.
/// A voxel source is read, not copied, until a modifier changes it in place, so
/// that every model made on the way, the copy included, is held to the budget.
pub(super) fn apply(
    def: &DerivedDef,
    model: Cow<'_, Built>,
    ctx: &mut Context,
) -> Result<Built, Error> {
    // A model made for this derivation, as from a grid, is owned and never copied.
    let (voxels_source, shapes_source) = match model {
        Cow::Owned(Built::Voxels(v)) => (Some(Cow::Owned(v)), None),
        Cow::Borrowed(Built::Voxels(v)) => (Some(Cow::Borrowed(v)), None),
        Cow::Owned(Built::Shapes(s)) => (None, Some(Cow::Owned(s))),
        Cow::Borrowed(Built::Shapes(s)) => (None, Some(Cow::Borrowed(s))),
        _ => (None, None),
    };
    match (voxels_source, shapes_source) {
        (None, None) => Ok(Built::Failed),
        (Some(source), _) => {
            let mut m = source;
            for (token, modifier) in &def.modifiers {
                m = Cow::Owned(voxels(m, *token, modifier, ctx)?);
            }
            let mut m = match m {
                Cow::Owned(v) => v,
                mut borrowed => {
                    writable(&mut borrowed, def.name, ctx)?;
                    borrowed.into_owned()
                }
            };
            m.name = def.name.text.to_owned();
            // Counted only once the model is kept, so that a model refused leaves the
            // budget as it was.
            let total = ctx.voxels.saturating_add(m.cells.len() as u64);
            if total > ctx.limits.max_voxels {
                return Err(def.name.error(
                    ErrorCode::LimitExceeded,
                    format!(
                        "With model `{}`, the document has more voxels than the limit of {}",
                        def.name.text, ctx.limits.max_voxels
                    ),
                ));
            }
            ctx.voxels = total;
            Ok(Built::Voxels(m))
        }
        (None, Some(source)) => {
            if def.voxels {
                return Err(def.source.error(
                    ErrorCode::InvalidArgument,
                    format!(
                        "`{}` is a model of primitives; derive it with `model`, not `voxels`",
                        def.source.text
                    ),
                ));
            }
            // Checked before the parts are copied, and counted once the model is kept.
            let parts = ctx
                .parts
                .saturating_add(source.shapes.len() + source.uses.len());
            if parts > MAX_DERIVED_PARTS {
                return Err(def.name.error(
                    ErrorCode::LimitExceeded,
                    format!("Derived models copy more than {MAX_DERIVED_PARTS} parts in all"),
                ));
            }
            let mut m = source.into_owned();
            m.name = def.name.text.to_owned();
            for (token, modifier) in &def.modifiers {
                shapes(&mut m, *token, modifier, ctx)?;
            }
            ctx.parts = parts;
            Ok(Built::Shapes(m))
        }
    }
}

fn shapes(
    m: &mut ShapeModel,
    token: Token,
    modifier: &Modifier,
    ctx: &Context,
) -> Result<(), Error> {
    if let Some(name) = modifier.voxels_only() {
        return Err(token.error(
            ErrorCode::InvalidArgument,
            format!("`{name}` works on voxel models only; this is a model of primitives"),
        ));
    }
    if let Some(g) = turn(modifier) {
        let o = m.origin;
        let around = |p: [f32; 3]| {
            let v = g.apply([p[0] - o[0], p[1] - o[1], p[2] - o[2]]);
            [o[0] + v[0], o[1] + v[1], o[2] + v[2]]
        };
        for s in &mut m.shapes {
            let (at, t) = s
                .place
                .map_or((s.at, Transform::IDENTITY), |p| (p.at, p.transform));
            let (at, transform) = (around(at), t.then(g));
            s.place = (at != s.at || !transform.is_identity()).then_some(Place { at, transform });
        }
        for u in &mut m.uses {
            u.at = around(u.at);
            u.transform = u.transform.then(g);
        }
        m.bounds = mapped_box(m.bounds.0, m.bounds.1, around);
        return Ok(());
    }
    match modifier {
        Modifier::Scale(n) => {
            m.unit = scaled_unit(m.unit, *n, token)?;
            let g = Transform::new([0; 3], [*n; 3]);
            for u in &mut m.uses {
                u.transform = u.transform.then(g);
            }
        }
        Modifier::Offset(v) => {
            m.origin = [0, 1, 2].map(|i| m.origin[i] - v[i]);
            check_origin(m.origin, token)?;
        }
        Modifier::Recolor(name) => {
            let p = palette_of(ctx, *name)?;
            let palette = &ctx.palettes[p];
            if let Some(&k) = m
                .keys
                .iter()
                .find(|&&k| !palette.keys.iter().any(|&(pk, _)| pk == k))
            {
                return Err(name.error(
                    ErrorCode::UnknownName,
                    format!(
                        "Key `{k}` of the model is not in palette `{}`",
                        palette.name
                    ),
                ));
            }
            m.palette = p;
        }
        Modifier::Swap((a, ta), (b, tb)) => {
            let palette = &ctx.palettes[m.palette];
            key_in(palette, *a, *ta)?;
            key_in(palette, *b, *tb)?;
            for k in &mut m.keys {
                if *k == *a {
                    *k = *b;
                } else if *k == *b {
                    *k = *a;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// The voxel model's sides along X, Y and Z.
fn dims(m: &VoxelModel) -> [usize; 3] {
    let [w, d, h] = m.size;
    [w as usize, h as usize, d as usize]
}

fn index(dims: [usize; 3], [x, y, z]: [usize; 3]) -> usize {
    (y * dims[2] + z) * dims[0] + x
}

/// A model of sides `dims` along X, Y and Z, its cells from `cell`, refused past the
/// limits before it is allocated.
fn remade(
    m: &VoxelModel,
    dims: [usize; 3],
    token: Token,
    ctx: &Context,
    cell: impl Fn([usize; 3]) -> u16,
) -> Result<VoxelModel, Error> {
    let count = check_box(dims, token, ctx)?;
    let mut cells = vec![0u16; count];
    for y in 0..dims[1] {
        for z in 0..dims[2] {
            for x in 0..dims[0] {
                cells[index(dims, [x, y, z])] = cell([x, y, z]);
            }
        }
    }
    Ok(VoxelModel {
        size: [dims[0] as u32, dims[2] as u32, dims[1] as u32],
        cells,
        ..m.clone_empty()
    })
}

/// The number of voxels of a box of sides `dims` along X, Y and Z, refused past the
/// side and voxel limits, before memory for it is allocated.
pub(super) fn check_box(dims: [usize; 3], token: Token, ctx: &Context) -> Result<usize, Error> {
    let side = ctx.limits.max_voxel_side.min(MAX_EXACT_SIDE) as usize;
    if dims.iter().any(|&s| s > side) {
        return Err(token.error(
            ErrorCode::LimitExceeded,
            format!(
                "With `{}`, a side is more than the limit of {side}",
                token.text
            ),
        ));
    }
    let count = dims.iter().fold(1u64, |a, &s| a.saturating_mul(s as u64));
    if count > ctx.limits.max_voxels.saturating_sub(ctx.voxels) {
        return Err(token.error(
            ErrorCode::LimitExceeded,
            format!(
                "With `{}`, the document has more voxels than the limit of {}",
                token.text, ctx.limits.max_voxels
            ),
        ));
    }
    // The cells hold two bytes each, which must fit in memory on this platform.
    usize::try_from(count)
        .ok()
        .filter(|c| c.checked_mul(2).is_some_and(|b| b <= isize::MAX as usize))
        .ok_or_else(|| {
            token.error(
                ErrorCode::LimitExceeded,
                format!(
                    "With `{}`, the model has more voxels than this platform can hold",
                    token.text
                ),
            )
        })
}

impl VoxelModel {
    /// The model without its cells, for one remade from it.
    fn clone_empty(&self) -> VoxelModel {
        VoxelModel {
            name: self.name.clone(),
            size: self.size,
            palette: self.palette,
            origin: self.origin,
            unit: self.unit,
            cells: Vec::new(),
            keys: self.keys.clone(),
            ao: self.ao,
            wind: self.wind.clone(),
        }
    }

    fn at(&self, dims: [usize; 3], p: [i64; 3]) -> u16 {
        if (0..3).any(|i| p[i] < 0 || p[i] >= dims[i] as i64) {
            return 0;
        }
        self.cells[index(dims, p.map(|v| v as usize))]
    }
}

const SIDES: [[i64; 3]; 6] = [
    [-1, 0, 0],
    [1, 0, 0],
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
];

fn voxels(
    m: Cow<'_, VoxelModel>,
    token: Token,
    modifier: &Modifier,
    ctx: &Context,
) -> Result<VoxelModel, Error> {
    // A model made on the way is held while the next one is made from it: its voxels
    // count toward the budget too. The source, already kept, is counted already.
    let held = match &m {
        Cow::Owned(v) => v.cells.len() as u64,
        Cow::Borrowed(_) => 0,
    };
    let ctx = &Context {
        voxels: ctx.voxels.saturating_add(held),
        ..*ctx
    };
    let dims = dims(&m);
    if let Some(g) = turn(modifier) {
        // A signed permutation: exact for flips and quarter turns.
        let r = g.linear.map(|row| row.map(|v| v.round() as i64));
        let mut out = [0usize; 3];
        for i in 0..3 {
            for j in 0..3 {
                if r[i][j] != 0 {
                    out[i] = dims[j];
                }
            }
        }
        // The inverse of a signed permutation is its transpose.
        let back = |q: [usize; 3]| {
            let doubled = q.map(|v| 2 * v as i64 + 1);
            let mut p = [0i64; 3];
            for i in 0..3 {
                for j in 0..3 {
                    if r[i][j] != 0 {
                        let shift = if r[i][j] < 0 { 2 * dims[j] as i64 } else { 0 };
                        p[j] = (doubled[i] - shift) * r[i][j];
                    }
                }
            }
            p.map(|v| (v - 1) / 2)
        };
        let mut made = remade(&m, out, token, ctx, |q| m.at(dims, back(q)))?;
        // The origin moves with the cells.
        let o = m.origin;
        let mut origin = [0.0f32; 3];
        for i in 0..3 {
            for j in 0..3 {
                if r[i][j] != 0 {
                    origin[i] =
                        r[i][j] as f32 * o[j] + if r[i][j] < 0 { dims[j] as f32 } else { 0.0 };
                }
            }
        }
        made.origin = origin;
        check_origin(made.origin, token)?;
        return Ok(made);
    }
    let mut m = m;
    match modifier {
        Modifier::Scale(n) => {
            let m = writable(&mut m, token, ctx)?;
            m.unit = scaled_unit(m.unit, *n, token)?;
        }
        Modifier::Offset(v) => {
            let m = writable(&mut m, token, ctx)?;
            m.origin = [0, 1, 2].map(|i| m.origin[i] - v[i]);
            check_origin(m.origin, token)?;
        }
        Modifier::Recolor(name) => {
            let m = writable(&mut m, token, ctx)?;
            let p = palette_of(ctx, *name)?;
            let palette = &ctx.palettes[p];
            if palette.keys.len() >= u16::MAX as usize {
                return Err(name.error(
                    ErrorCode::LimitExceeded,
                    format!(
                        "Palette `{}` has more than {} keys, the most a model can use",
                        palette.name,
                        u16::MAX - 1
                    ),
                ));
            }
            let mut to = vec![0u16; m.keys.len() + 1];
            let mut used = vec![false; m.keys.len() + 1];
            for &c in &m.cells {
                used[c as usize] = true;
            }
            for (i, &k) in m.keys.iter().enumerate() {
                if !used[i + 1] {
                    continue;
                }
                let Some(j) = palette.keys.iter().position(|&(pk, _)| pk == k) else {
                    return Err(name.error(
                        ErrorCode::UnknownName,
                        format!(
                            "Key `{k}` of the model is not in palette `{}`",
                            palette.name
                        ),
                    ));
                };
                // A fully transparent key is empty space, as in a model written out.
                to[i + 1] = if palette.keys[j].1.a == 0 {
                    0
                } else {
                    j as u16 + 1
                };
            }
            for c in &mut m.cells {
                *c = to[*c as usize];
            }
            m.palette = p;
            m.keys = palette.keys.iter().map(|&(k, _)| k).collect();
        }
        Modifier::Swap((a, ta), (b, tb)) => {
            let m = writable(&mut m, token, ctx)?;
            let palette = &ctx.palettes[m.palette];
            let ia = key_in(palette, *a, *ta)? as u16 + 1;
            let ib = key_in(palette, *b, *tb)? as u16 + 1;
            let clear = |i: u16| palette.keys[i as usize - 1].1.a == 0;
            let (to_a, to_b) = (
                if clear(ib) { 0 } else { ib },
                if clear(ia) { 0 } else { ia },
            );
            for c in &mut m.cells {
                if *c == ia {
                    *c = to_a;
                } else if *c == ib {
                    *c = to_b;
                }
            }
        }
        Modifier::Hollow => {
            let m = writable(&mut m, token, ctx)?;
            let palette = &ctx.palettes[m.palette];
            let opaque = |c: u16| c != 0 && palette.keys[c as usize - 1].1.is_opaque();
            // The voxels to empty, one bit each, so that the model is not copied.
            let mut inner = vec![0u64; m.cells.len().div_ceil(64)];
            for y in 0..dims[1] {
                for z in 0..dims[2] {
                    for x in 0..dims[0] {
                        let p = [x as i64, y as i64, z as i64];
                        let inside = SIDES
                            .iter()
                            .all(|s| opaque(m.at(dims, [p[0] + s[0], p[1] + s[1], p[2] + s[2]])));
                        if inside {
                            let i = index(dims, [x, y, z]);
                            inner[i / 64] |= 1 << (i % 64);
                        }
                    }
                }
            }
            for (i, c) in m.cells.iter_mut().enumerate() {
                if inner[i / 64] >> (i % 64) & 1 == 1 {
                    *c = 0;
                }
            }
        }
        Modifier::Pad(n) => {
            let n = *n as usize;
            let out = dims.map(|s| s.saturating_add(2 * n));
            let shift = n as i64;
            let mut made = remade(&m, out, token, ctx, |q| {
                m.at(dims, q.map(|v| v as i64 - shift))
            })?;
            made.origin = m.origin.map(|o| o + n as f32);
            check_origin(made.origin, token)?;
            return Ok(made);
        }
        Modifier::Crop => {
            let mut lo = [usize::MAX; 3];
            let mut hi = [0usize; 3];
            for y in 0..dims[1] {
                for z in 0..dims[2] {
                    for x in 0..dims[0] {
                        if m.cells[index(dims, [x, y, z])] != 0 {
                            let p = [x, y, z];
                            for i in 0..3 {
                                lo[i] = lo[i].min(p[i]);
                                hi[i] = hi[i].max(p[i] + 1);
                            }
                        }
                    }
                }
            }
            if lo[0] == usize::MAX {
                return Err(token.error(
                    ErrorCode::InvalidArgument,
                    "`crop` needs a model with a voxel; this one is empty",
                ));
            }
            let out = [0, 1, 2].map(|i| hi[i] - lo[i]);
            let mut made = remade(&m, out, token, ctx, |q| {
                m.at(dims, [0, 1, 2].map(|i| (q[i] + lo[i]) as i64))
            })?;
            made.origin = [0, 1, 2].map(|i| m.origin[i] - lo[i] as f32);
            return Ok(made);
        }
        Modifier::Outline(key, t) => {
            let palette = &ctx.palettes[m.palette];
            let k = key_in(palette, *key, *t)?;
            if palette.keys[k].1.a == 0 {
                return Err(t.error(
                    ErrorCode::InvalidArgument,
                    format!("Key `{key}` is fully transparent: an outline of it is empty"),
                ));
            }
            let out = dims.map(|s| s + 2);
            let mut made = remade(&m, out, token, ctx, |q| {
                let p = q.map(|v| v as i64 - 1);
                let own = m.at(dims, p);
                if own != 0 {
                    return own;
                }
                let touches = SIDES
                    .iter()
                    .any(|s| m.at(dims, [p[0] + s[0], p[1] + s[1], p[2] + s[2]]) != 0);
                if touches { k as u16 + 1 } else { 0 }
            })?;
            made.origin = m.origin.map(|o| o + 1.0);
            check_origin(made.origin, token)?;
            return Ok(made);
        }
        _ => {}
    }
    Ok(m.into_owned())
}

/// `m`, to change in place: copied first when it is still the source, once the copy
/// is known to fit in the voxel budget.
fn writable<'m>(
    m: &'m mut Cow<'_, VoxelModel>,
    token: Token,
    ctx: &Context,
) -> Result<&'m mut VoxelModel, Error> {
    if let Cow::Borrowed(source) = m {
        if ctx.voxels.saturating_add(source.cells.len() as u64) > ctx.limits.max_voxels {
            return Err(token.error(
                ErrorCode::LimitExceeded,
                format!(
                    "With `{}`, the document has more voxels than the limit of {}",
                    token.text, ctx.limits.max_voxels
                ),
            ));
        }
    }
    Ok(m.to_mut())
}
