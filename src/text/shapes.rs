//! `model NAME palette=P [unit=U] [origin=x,y,z]` and its parts: primitives (#18),
//! models used in it and mirrored copies (#19).

use std::collections::{HashMap, HashSet};

use super::lex::{Node, Token};
use super::{
    Header, MAX_ORIGIN, MAX_UNIT, MIN_UNIT, Parsed, Parser, check_name, decimal, duplicate,
    first_error, length, no_children, vector,
};
use crate::document::Entry;
use crate::model::use_bounds;
use crate::palette::Palette;
use crate::primitive::{
    Group, Kind, MAX_SEGMENTS, MIN_RINGS, MIN_SEGMENTS, Place, Shape, ShapeModel, Use, bounds,
    union,
};
use crate::transform::Transform;
use crate::voxel::VoxelModel;
use crate::{Error, ErrorCode, Position};

/// The most parts in one model.
pub(crate) const MAX_SHAPES: usize = 4096;

/// The largest scale of a part along an axis.
const MAX_SCALE: f32 = 1024.0;

const KINDS: &str = "`box`, `wedge`, `prism`, `cylinder`, `cone`, `sphere` or `plane`";

/// A model of primitives as written, before its keys are looked up in its palette.
pub(crate) struct ShapeModelDef<'a> {
    pub name: Token<'a>,
    pub palette: Token<'a>,
    pub origin: Option<[f32; 3]>,
    pub unit: f32,
    pub parts: Vec<PartDef<'a>>,
}

/// A line of a model: a part, named or not.
pub(crate) struct PartDef<'a> {
    pub name: Option<Token<'a>>,
    pub what: What<'a>,
}

/// What a part is.
pub(crate) enum What<'a> {
    /// A primitive, turned and scaled about its `at=`.
    Shape {
        shape: Box<ShapeDef<'a>>,
        rotate: [i32; 3],
        scale: [f32; 3],
    },
    /// Another model, its origin placed at `at`.
    Use {
        model: Token<'a>,
        at: [f32; 3],
        rotate: [i32; 3],
        scale: [f32; 3],
    },
    /// A copy of the part `of`, mirrored across `axis` through the model's origin.
    Mirror { axis: usize, of: Token<'a> },
}

/// A primitive as written: its kind and place, and its key for each group of
/// [`Group::ALL`].
pub(crate) struct ShapeDef<'a> {
    pub kind: Kind,
    pub at: [f32; 3],
    pub keys: [Token<'a>; 7],
}

/// Options of a primitive line: `key=value` words after the kind.
struct Options<'a> {
    pairs: Vec<(Token<'a>, Token<'a>)>,
}

impl<'a> Options<'a> {
    fn new(tokens: &[Token<'a>]) -> Parsed<Self> {
        let mut pairs: Vec<(Token<'a>, Token<'a>)> = Vec::new();
        for &token in tokens {
            let Some((key, value)) = token.text.split_once('=').filter(|(k, _)| !k.is_empty())
            else {
                return Err(token.error(
                    ErrorCode::Syntax,
                    format!("Expected `key=value`, not `{}`", token.text),
                ));
            };
            if pairs.iter().any(|(k, _)| k.text == key) {
                return Err(
                    token.error(ErrorCode::Syntax, format!("Option `{key}` is given twice"))
                );
            }
            pairs.push((
                Token {
                    text: key,
                    pos: token.pos,
                },
                Token {
                    text: value,
                    pos: token.at(key.chars().count() + 1),
                },
            ));
        }
        Ok(Self { pairs })
    }

    fn take(&mut self, key: &str) -> Option<Token<'a>> {
        let i = self.pairs.iter().position(|(k, _)| k.text == key)?;
        Some(self.pairs.remove(i).1)
    }

    fn required(&mut self, key: &str, line: &Node<'a>, what: &str) -> Parsed<Token<'a>> {
        self.take(key).ok_or_else(|| {
            let last = line.line.tokens[line.line.tokens.len() - 1];
            last.end_error(format!("Expected `{key}=`: {what}"))
        })
    }
}

/// A positive decimal of at most [`MAX_ORIGIN`] units.
fn extent(token: Token) -> Parsed<f32> {
    match decimal(token.text) {
        Some(v) if v > 0.0 && v <= MAX_ORIGIN => Ok(v),
        Some(_) => Err(token.error(
            ErrorCode::InvalidArgument,
            format!(
                "A size is more than 0 and at most {MAX_ORIGIN} units, not `{}`",
                token.text
            ),
        )),
        None => Err(token.error(
            ErrorCode::Syntax,
            format!("Expected a size such as `4` or `1.5`, not `{}`", token.text),
        )),
    }
}

/// `N` positive decimals joined by `x`.
fn extents<const N: usize>(token: Token, example: &str) -> Parsed<[f32; N]> {
    let parts: Vec<&str> = token.text.split('x').collect();
    if parts.len() != N {
        return Err(token.error(
            ErrorCode::Syntax,
            format!("Expected a size such as `{example}`, not `{}`", token.text),
        ));
    }
    let mut out = [0.0; N];
    let mut offset = 0;
    for (slot, part) in out.iter_mut().zip(&parts) {
        *slot = extent(Token {
            text: part,
            pos: token.at(offset),
        })?;
        offset += part.chars().count() + 1;
    }
    Ok(out)
}

/// A whole number from `min` to `max`.
fn count(token: Token, min: u32, max: u32, what: &str) -> Parsed<u32> {
    match token.text.parse::<u32>() {
        Ok(n) if token.text.bytes().all(|b| b.is_ascii_digit()) && (min..=max).contains(&n) => {
            Ok(n)
        }
        _ => Err(token.error(
            ErrorCode::InvalidArgument,
            format!("{what} are {min} to {max}, not `{}`", token.text),
        )),
    }
}

impl<'a> Parser<'a, '_> {
    /// `model NAME palette=P [unit=U] [origin=x,y,z]` with one primitive per line.
    pub(super) fn shape_model(&mut self, node: &Node<'a>) -> Parsed<()> {
        let mut header = Header::new(node, "model")?;
        let name = header.name;
        if let Some(extra) = header.args.first() {
            return Err(extra.error(
                ErrorCode::Syntax,
                format!(
                    "Unexpected `{}` after the model's name; a model takes options only",
                    extra.text
                ),
            ));
        }
        let palette = header.option("palette").ok_or_else(|| {
            node.line.tokens[node.line.tokens.len() - 1]
                .end_error("Expected `palette=NAME`: the palette of the model's keys".to_owned())
        });
        let palette = palette.and_then(|p| check_name(p).map(|_| p));
        let origin = header
            .option("origin")
            .map(|t| {
                let v = vector(t)?;
                if v.iter().any(|c| c.abs() > MAX_ORIGIN) {
                    return Err(t.error(
                        ErrorCode::InvalidArgument,
                        format!("An origin is within {MAX_ORIGIN} units on each axis"),
                    ));
                }
                Ok(v)
            })
            .transpose();
        let unit = header
            .option("unit")
            .map(|t| {
                let u = length(t)?;
                if !(MIN_UNIT..=MAX_UNIT).contains(&u) {
                    return Err(t.error(
                        ErrorCode::InvalidArgument,
                        format!("A unit is 1/65536 to {MAX_UNIT} meters, not `{}`", t.text),
                    ));
                }
                Ok(u)
            })
            .transpose();
        let rest = header.finish("model", "`palette=`, `origin=` or `unit=`");
        let first = first_error([
            palette.as_ref().err(),
            origin.as_ref().err(),
            unit.as_ref().err(),
            rest.as_ref().err(),
        ]);
        let (Ok(palette), Ok(origin), Ok(unit), Ok(())) = (palette, origin, unit, first.clone())
        else {
            return Err(first
                .err()
                .unwrap_or_else(|| name.error(ErrorCode::Syntax, "Malformed model header")));
        };
        let mut parts = Vec::new();
        for child in &node.children {
            if parts.len() == MAX_SHAPES {
                self.errors.push(child.line.first().error(
                    ErrorCode::LimitExceeded,
                    format!("A model has at most {MAX_SHAPES} parts"),
                ));
                break;
            }
            match part(child) {
                Ok(p) => parts.push(p),
                Err(e) => self.errors.push(e),
            }
        }
        self.shape_models.push(ShapeModelDef {
            name,
            palette,
            origin,
            unit: unit.unwrap_or(1.0 / 16.0),
            parts,
        });
        self.order.push((true, self.shape_models.len() - 1));
        Ok(())
    }
}

/// One line of a model: `[part NAME] KIND options`, `[part NAME] use=MODEL options` or
/// `mirror x|y|z part=A as=B`.
fn part<'a>(node: &Node<'a>) -> Parsed<PartDef<'a>> {
    no_children(node, "a part")?;
    let tokens = &node.line.tokens;
    match tokens[0].text {
        "mirror" => mirror(node),
        "part" => {
            let Some(&name) = tokens.get(1) else {
                return Err(tokens[0].end_error("Expected the part's name after `part`".to_owned()));
            };
            check_name(name)?;
            if tokens.len() < 3 {
                return Err(name.end_error(
                    "Expected a primitive or `use=MODEL` after the part's name".to_owned(),
                ));
            }
            Ok(PartDef {
                name: Some(name),
                what: body(node, &tokens[2..])?,
            })
        }
        _ => Ok(PartDef {
            name: None,
            what: body(node, tokens)?,
        }),
    }
}

/// A part's words after its name: a primitive's kind and options, or options with
/// `use=`.
fn body<'a>(node: &Node<'a>, tokens: &[Token<'a>]) -> Parsed<What<'a>> {
    if tokens[0].text.contains('=') {
        let mut options = Options::new(tokens)?;
        let model = options.required("use", node, "the model the part uses")?;
        check_name(model)?;
        let at = options
            .take("at")
            .map(place)
            .transpose()?
            .unwrap_or([0.0; 3]);
        let (rotate, scale) = turned(&mut options)?;
        if let Some((k, _)) = options.pairs.first() {
            return Err(k.error(
                ErrorCode::Syntax,
                format!(
                    "Unknown option `{}` for a part that uses a model; expected `use=`, `at=`, `rotate=` or `scale=`",
                    k.text
                ),
            ));
        }
        return Ok(What::Use {
            model,
            at,
            rotate,
            scale,
        });
    }
    let mut options = Options::new(&tokens[1..])?;
    let (rotate, scale) = turned(&mut options)?;
    let shape = shape(node, tokens[0], options)?;
    Ok(What::Shape {
        shape: Box::new(shape),
        rotate,
        scale,
    })
}

/// `mirror x|y|z part=A as=B`.
fn mirror<'a>(node: &Node<'a>) -> Parsed<PartDef<'a>> {
    let tokens = &node.line.tokens;
    let Some(&axis) = tokens.get(1) else {
        return Err(
            tokens[0].end_error("Expected the axis to mirror across: `x`, `y` or `z`".to_owned())
        );
    };
    let axis_index = match axis.text {
        "x" => 0,
        "y" => 1,
        "z" => 2,
        other => {
            return Err(axis.error(
                ErrorCode::Syntax,
                format!("Expected the axis to mirror across, `x`, `y` or `z`, not `{other}`"),
            ));
        }
    };
    let mut options = Options::new(&tokens[2..])?;
    let of = options.required("part", node, "the part to mirror")?;
    check_name(of)?;
    let name = options.required("as", node, "the name of the mirrored copy")?;
    check_name(name)?;
    if let Some((k, _)) = options.pairs.first() {
        return Err(k.error(
            ErrorCode::Syntax,
            format!(
                "Unknown option `{}` for a mirror; expected `part=` or `as=`",
                k.text
            ),
        ));
    }
    Ok(PartDef {
        name: Some(name),
        what: What::Mirror {
            axis: axis_index,
            of,
        },
    })
}

/// A place within [`MAX_ORIGIN`] units on each axis.
fn place(t: Token) -> Parsed<[f32; 3]> {
    let v = vector(t)?;
    if v.iter().any(|c| c.abs() > MAX_ORIGIN) {
        return Err(t.error(
            ErrorCode::InvalidArgument,
            format!("A place is within {MAX_ORIGIN} units on each axis"),
        ));
    }
    Ok(v)
}

/// `rotate=` and `scale=`, taken from `options`: no turn and a scale of 1 when absent.
fn turned(options: &mut Options) -> Parsed<([i32; 3], [f32; 3])> {
    let rotate = options.take("rotate").map(rotation).transpose()?;
    let scale = options.take("scale").map(scaling).transpose()?;
    Ok((rotate.unwrap_or([0; 3]), scale.unwrap_or([1.0; 3])))
}

/// `x,y,z`: whole degrees about X, Y and Z, each from -360 to 360.
fn rotation(token: Token) -> Parsed<[i32; 3]> {
    let parts: Vec<&str> = token.text.split(',').collect();
    if parts.len() != 3 {
        return Err(token.error(
            ErrorCode::Syntax,
            format!(
                "Expected degrees about X, Y and Z, such as `0,90,0`, not `{}`",
                token.text
            ),
        ));
    }
    let mut out = [0; 3];
    let mut offset = 0;
    for (slot, part) in out.iter_mut().zip(&parts) {
        let digits = part.strip_prefix('-').unwrap_or(part);
        let value =
            (!digits.is_empty() && digits.len() <= 4 && digits.bytes().all(|b| b.is_ascii_digit()))
                .then(|| part.parse::<i32>().ok())
                .flatten();
        match value {
            Some(v) if (-360..=360).contains(&v) => *slot = v,
            _ => {
                return Err(Error::at(
                    token.at(offset),
                    ErrorCode::InvalidArgument,
                    format!("A rotation is whole degrees from -360 to 360, not `{part}`"),
                ));
            }
        }
        offset += part.chars().count() + 1;
    }
    Ok(out)
}

/// `s` or `x,y,z`: a positive scale, the same on every axis or one per axis.
fn scaling(token: Token) -> Parsed<[f32; 3]> {
    let parts: Vec<&str> = token.text.split(',').collect();
    if parts.len() != 1 && parts.len() != 3 {
        return Err(token.error(
            ErrorCode::Syntax,
            format!(
                "Expected a scale such as `2` or `1,2,1`, not `{}`",
                token.text
            ),
        ));
    }
    let mut values = Vec::with_capacity(3);
    let mut offset = 0;
    for part in &parts {
        let at = token.at(offset);
        match decimal(part) {
            Some(v) if v > 0.0 && v <= MAX_SCALE => values.push(v),
            Some(v) if v < 0.0 => {
                return Err(Error::at(
                    at,
                    ErrorCode::InvalidArgument,
                    format!("A scale is positive, not `{part}`; `mirror` reflects a part"),
                ));
            }
            Some(_) => {
                return Err(Error::at(
                    at,
                    ErrorCode::InvalidArgument,
                    format!("A scale is more than 0 and at most {MAX_SCALE}, not `{part}`"),
                ));
            }
            None => {
                return Err(Error::at(
                    at,
                    ErrorCode::Syntax,
                    format!("Expected a scale such as `2` or `0.5`, not `{part}`"),
                ));
            }
        }
        offset += part.chars().count() + 1;
    }
    Ok(if values.len() == 1 {
        [values[0]; 3]
    } else {
        [values[0], values[1], values[2]]
    })
}

/// A primitive: its kind's keyword and its options, `rotate=` and `scale=` taken.
fn shape<'a>(
    node: &Node<'a>,
    keyword: Token<'a>,
    mut options: Options<'a>,
) -> Parsed<ShapeDef<'a>> {
    let kind = match keyword.text {
        "box" | "wedge" | "prism" => {
            let size = options.required("size", node, "the shape's size, such as `4x2x3`")?;
            let s = extents::<3>(size, "4x2x3")?;
            match keyword.text {
                "box" => Kind::Box(s),
                "wedge" => Kind::Wedge(s),
                _ => Kind::Prism(s),
            }
        }
        "plane" => {
            let size = options.required("size", node, "the plane's size, such as `4x2`")?;
            Kind::Plane(extents::<2>(size, "4x2")?)
        }
        "cylinder" | "cone" | "sphere" => {
            let radius = extent(options.required("radius", node, "the radius")?)?;
            let segments = options
                .take("segments")
                .map(|t| count(t, MIN_SEGMENTS, MAX_SEGMENTS, "Segments"))
                .transpose()?
                .unwrap_or(8);
            match keyword.text {
                "sphere" => {
                    let rings = options
                        .take("rings")
                        .map(|t| count(t, MIN_RINGS, MAX_SEGMENTS, "Rings"))
                        .transpose()?
                        .unwrap_or((segments / 2).max(MIN_RINGS));
                    Kind::Sphere {
                        radius,
                        segments,
                        rings,
                    }
                }
                _ => {
                    let height = extent(options.required("height", node, "the height")?)?;
                    if keyword.text == "cylinder" {
                        Kind::Cylinder {
                            radius,
                            height,
                            segments,
                        }
                    } else {
                        Kind::Cone {
                            radius,
                            height,
                            segments,
                        }
                    }
                }
            }
        }
        other => {
            return Err(keyword.error(
                ErrorCode::Syntax,
                format!("Unknown primitive `{other}`; expected {KINDS}"),
            ));
        }
    };
    let at = options
        .take("at")
        .map(place)
        .transpose()?
        .unwrap_or([0.0; 3]);
    let key = options.required("key", node, "the palette key of the whole shape")?;
    let groups = kind.groups();
    let sides = options.take("sides");
    let mut keys = [key; 7];
    // `sides=` first, then each group by name, which wins over it.
    if let Some(sides) = sides {
        if groups.is_empty() {
            return Err(sides.error(
                ErrorCode::Syntax,
                format!("A {} has no sides to key apart", kind.keyword()),
            ));
        }
        for (i, g) in Group::ALL.iter().enumerate() {
            if !matches!(g, Group::Top | Group::Bottom) && groups.contains(g) {
                keys[i] = sides;
            }
        }
    }
    for (i, g) in Group::ALL.iter().enumerate() {
        if *g == Group::Sides {
            continue;
        }
        if let Some(t) = options.take(g.name()) {
            if !groups.contains(g) {
                return Err(t.error(
                    ErrorCode::Syntax,
                    format!("A {} has no `{}` faces", kind.keyword(), g.name()),
                ));
            }
            keys[i] = t;
        }
    }
    if let Some((k, _)) = options.pairs.first() {
        let mut allowed = match kind {
            Kind::Box(_) | Kind::Wedge(_) | Kind::Prism(_) | Kind::Plane(_) => "`size=`, ",
            Kind::Sphere { .. } => "`radius=`, `segments=`, `rings=`, ",
            _ => "`radius=`, `height=`, `segments=`, ",
        }
        .to_owned();
        allowed.push_str("`at=`, `rotate=`, `scale=`, `key=`");
        for g in groups {
            allowed.push_str(&format!(", `{}=`", g.name()));
        }
        return Err(k.error(
            ErrorCode::Syntax,
            format!(
                "Unknown option `{}` for a {}; expected {allowed}",
                k.text,
                kind.keyword()
            ),
        ));
    }
    for t in keys {
        let mut chars = t.text.chars();
        if chars.next().is_none() || chars.next().is_some() {
            return Err(t.error(
                ErrorCode::Syntax,
                format!("A key is one character, not `{}`", t.text),
            ));
        }
    }
    Ok(ShapeDef { kind, at, keys })
}

/// The error for a key not in the palette, at its place.
pub(crate) fn unknown_key(token: Token, palette: &str) -> Error {
    token.error(
        ErrorCode::UnknownName,
        format!("Key `{}` is not in palette `{palette}`", token.text),
    )
}

/// What a model's part refers to, once resolved: a model of primitives by its
/// definition's index, or a voxel model by its index among those kept.
#[derive(Clone, Copy)]
enum Target {
    Shapes(usize),
    Voxels(usize),
}

/// Where a part went in a resolved model: among its shapes or its uses.
#[derive(Clone, Copy)]
enum Slot {
    Shape(usize),
    Use(usize),
}

const NEW: u8 = 0;
const OPEN: u8 = 1;
const DONE: u8 = 2;
const FAILED: u8 = 3;

impl<'a> Parser<'a, '_> {
    /// Resolves the models of primitives: their keys, the models they use, and then
    /// each model's geometry after the models it uses. Returns the models kept, in
    /// definition order, and each definition's index among them.
    pub(super) fn resolve_shapes(
        &mut self,
        index: &HashMap<&str, usize>,
        palettes: &[Palette],
        written: &HashSet<&str>,
        repeated: &HashSet<(bool, usize)>,
        kept_voxels: &[Option<usize>],
        voxels: &[VoxelModel],
    ) -> (Vec<ShapeModel>, Vec<Option<usize>>) {
        let count = self.shape_models.len();
        // Every model by name, of either kind, that is not a repeated name.
        let mut by_name: HashMap<&str, (bool, usize)> = HashMap::new();
        for &(shaped, i) in &self.order {
            if repeated.contains(&(shaped, i)) {
                continue;
            }
            let name = if shaped {
                self.shape_models[i].name.text
            } else {
                self.models[i].name.text
            };
            by_name.insert(name, (shaped, i));
        }
        let mut palette_of = vec![0usize; count];
        let mut edges: Vec<Vec<(Target, Token<'a>)>> = vec![Vec::new(); count];
        let mut ok = vec![false; count];
        for (d, def) in self.shape_models.iter().enumerate() {
            if repeated.contains(&(true, d)) {
                continue;
            }
            let mut good = true;
            match index.get(def.palette.text) {
                Some(&p) => {
                    palette_of[d] = p;
                    for part in &def.parts {
                        let What::Shape { shape, .. } = &part.what else {
                            continue;
                        };
                        for t in shape.keys {
                            let key = t.text.chars().next().unwrap_or('.');
                            if !palettes[p].keys.iter().any(|&(k, _)| k == key) {
                                if self.errors.keeps(Some(t.pos)) {
                                    self.errors.push(unknown_key(t, &palettes[p].name));
                                }
                                good = false;
                            }
                        }
                    }
                }
                None => {
                    // A palette with errors of its own has them reported already.
                    if !written.contains(def.palette.text) {
                        self.errors.push(def.palette.error(
                            ErrorCode::UnknownName,
                            format!("Unknown palette `{}`", def.palette.text),
                        ));
                    }
                    good = false;
                }
            }
            // Part names, each once; a mirror copies a part written before it.
            let mut names: HashMap<&str, Position> = HashMap::new();
            for part in &def.parts {
                if let What::Mirror { of, .. } = &part.what {
                    if !names.contains_key(of.text) {
                        self.errors.push(of.error(
                            ErrorCode::UnknownName,
                            format!(
                                "Unknown part `{}`; a mirror copies a part written before it",
                                of.text
                            ),
                        ));
                        good = false;
                    }
                }
                if let Some(name) = part.name {
                    if let Some(&first) = names.get(name.text) {
                        self.errors.push(duplicate(name, "Part", first, self.names));
                        good = false;
                    } else {
                        names.insert(name.text, name.pos);
                    }
                }
                if let What::Use { model, .. } = &part.what {
                    match by_name.get(model.text) {
                        None => {
                            self.errors.push(model.error(
                                ErrorCode::UnknownName,
                                format!("Unknown model `{}`", model.text),
                            ));
                            good = false;
                        }
                        Some(&(true, j)) => edges[d].push((Target::Shapes(j), *model)),
                        // A voxel model with errors has them reported already.
                        Some(&(false, j)) => match kept_voxels[j] {
                            Some(k) => edges[d].push((Target::Voxels(k), *model)),
                            None => good = false,
                        },
                    }
                }
            }
            ok[d] = good;
        }

        // Each model after the models it uses; a cycle or a chain too deep fails.
        let mut state: Vec<u8> = ok.iter().map(|&g| if g { NEW } else { FAILED }).collect();
        let mut depth = vec![1usize; count];
        let mut topo = Vec::new();
        for start in 0..count {
            if state[start] != NEW {
                continue;
            }
            state[start] = OPEN;
            let mut stack = vec![(start, 0usize)];
            while let Some(top) = stack.last_mut() {
                let (i, k) = *top;
                if state[i] == OPEN && k < edges[i].len() {
                    top.1 += 1;
                    let (Target::Shapes(j), token) = edges[i][k] else {
                        continue;
                    };
                    match state[j] {
                        NEW => {
                            state[j] = OPEN;
                            stack.push((j, 0));
                        }
                        OPEN => {
                            self.errors.push(token.error(
                                ErrorCode::Cycle,
                                format!(
                                    "Model `{}` uses itself through `use=`",
                                    self.shape_models[j].name.text
                                ),
                            ));
                            state[i] = FAILED;
                        }
                        FAILED => state[i] = FAILED,
                        _ => {}
                    }
                    continue;
                }
                stack.pop();
                if state[i] == OPEN {
                    depth[i] = 1 + edges[i]
                        .iter()
                        .map(|(t, _)| match *t {
                            Target::Shapes(j) => depth[j],
                            Target::Voxels(_) => 1,
                        })
                        .max()
                        .unwrap_or(0);
                    if depth[i] > self.limits.max_nesting {
                        let name = self.shape_models[i].name;
                        self.errors.push(name.error(
                            ErrorCode::LimitExceeded,
                            format!(
                                "Model `{}` nests the models it uses more than the limit of {} deep",
                                name.text, self.limits.max_nesting
                            ),
                        ));
                        state[i] = FAILED;
                    } else {
                        state[i] = DONE;
                        topo.push(i);
                    }
                }
                if state[i] == FAILED {
                    if let Some(parent) = stack.last() {
                        state[parent.0] = FAILED;
                    }
                }
            }
        }

        // Kept models are numbered in definition order, then built in `topo` order.
        let mut kept: Vec<Option<usize>> = vec![None; count];
        let mut kept_count = 0;
        for d in 0..count {
            if state[d] == DONE {
                kept[d] = Some(kept_count);
                kept_count += 1;
            }
        }
        let mut slots: Vec<Option<ShapeModel>> = vec![None; kept_count];
        for d in topo {
            let model = self.build_shape_model(
                d,
                &edges[d],
                &kept,
                palette_of[d],
                palettes,
                voxels,
                &slots,
            );
            slots[kept[d].unwrap_or(0)] = Some(model);
        }
        (slots.into_iter().flatten().collect(), kept)
    }

    /// The model of primitives of definition `d`, whose parts use `edges` in order,
    /// once the models they use are in `slots`.
    #[allow(clippy::too_many_arguments)]
    fn build_shape_model(
        &self,
        d: usize,
        edges: &[(Target, Token<'a>)],
        kept: &[Option<usize>],
        p: usize,
        palettes: &[Palette],
        voxels: &[VoxelModel],
        slots: &[Option<ShapeModel>],
    ) -> ShapeModel {
        let def = &self.shape_models[d];
        let palette = &palettes[p];
        // The keys the shapes use, in palette order, each once.
        let mut used = vec![false; palette.keys.len()];
        for part in &def.parts {
            if let What::Shape { shape, .. } = &part.what {
                for t in shape.keys {
                    let key = t.text.chars().next().unwrap_or('.');
                    if let Some(i) = palette.keys.iter().position(|&(k, _)| k == key) {
                        used[i] = true;
                    }
                }
            }
        }
        let keys: Vec<char> = palette
            .keys
            .iter()
            .zip(&used)
            .filter(|(_, u)| **u)
            .map(|(&(k, _), _)| k)
            .collect();
        let mut shapes: Vec<Shape> = Vec::new();
        let mut uses: Vec<Use> = Vec::new();
        let mut slot_of: HashMap<&str, Slot> = HashMap::new();
        let mut edge = 0;
        for part in &def.parts {
            let slot = match &part.what {
                What::Shape {
                    shape,
                    rotate,
                    scale,
                } => {
                    let transform = Transform::new(*rotate, *scale);
                    shapes.push(Shape {
                        kind: shape.kind,
                        at: shape.at,
                        keys: shape.keys.map(|t| {
                            let key = t.text.chars().next().unwrap_or('.');
                            keys.iter().position(|&k| k == key).unwrap_or(0) as u16
                        }),
                        place: (!transform.is_identity()).then_some(Place {
                            at: shape.at,
                            transform,
                        }),
                    });
                    Slot::Shape(shapes.len() - 1)
                }
                What::Use {
                    model,
                    at,
                    rotate,
                    scale,
                } => {
                    let entry = match edges[edge].0 {
                        Target::Shapes(j) => Entry::Shapes(kept[j].unwrap_or(0)),
                        Target::Voxels(k) => Entry::Voxels(k),
                    };
                    edge += 1;
                    uses.push(Use {
                        name: part.name.map_or(model.text, |n| n.text).to_owned(),
                        model: entry,
                        at: *at,
                        transform: Transform::new(*rotate, *scale),
                    });
                    Slot::Use(uses.len() - 1)
                }
                // Mirrors are made once the origin is known.
                What::Mirror { .. } => continue,
            };
            if let Some(name) = part.name {
                slot_of.insert(name.text, slot);
            }
        }
        // The box around a model this one uses, in this one's units.
        let used_box = |u: &Use| -> ([f32; 3], [f32; 3]) {
            let (inner, origin, unit) = match u.model {
                Entry::Voxels(k) => {
                    let m = &voxels[k];
                    let [w, depth, h] = m.size.map(|s| s as f32);
                    (([0.0; 3], [w, h, depth]), m.origin, m.unit)
                }
                Entry::Shapes(k) => match &slots[k] {
                    Some(m) => (m.bounds, m.origin, m.unit),
                    None => (([0.0; 3], [0.0; 3]), [0.0; 3], def.unit),
                },
            };
            use_bounds(def.unit, u, inner, origin, unit)
        };
        let around = |shapes: &[Shape], uses: &[Use]| {
            let mut b = (!shapes.is_empty()).then(|| bounds(shapes));
            for u in uses {
                let ub = used_box(u);
                b = Some(b.map_or(ub, |b| union(b, ub)));
            }
            b.unwrap_or(([0.0; 3], [0.0; 3]))
        };
        // The pivot defaults to the middle of the base of the parts' box, mirrored
        // copies aside.
        let (min, max) = around(&shapes, &uses);
        let origin =
            def.origin
                .unwrap_or([(min[0] + max[0]) / 2.0, min[1], (min[2] + max[2]) / 2.0]);
        let reflect = |at: [f32; 3], axis: usize| {
            let mut out = at;
            out[axis] = 2.0 * origin[axis] - at[axis];
            out
        };
        for part in &def.parts {
            let What::Mirror { axis, of } = &part.what else {
                continue;
            };
            let Some(&from) = slot_of.get(of.text) else {
                continue;
            };
            let slot = match from {
                Slot::Shape(s) => {
                    let mut copy = shapes[s].clone();
                    let (at, transform) = copy
                        .place
                        .map_or((copy.at, Transform::IDENTITY), |p| (p.at, p.transform));
                    copy.place = Some(Place {
                        at: reflect(at, *axis),
                        transform: transform.mirrored(*axis),
                    });
                    shapes.push(copy);
                    Slot::Shape(shapes.len() - 1)
                }
                Slot::Use(u) => {
                    let mut copy = uses[u].clone();
                    copy.at = reflect(copy.at, *axis);
                    copy.transform = copy.transform.mirrored(*axis);
                    if let Some(name) = part.name {
                        copy.name = name.text.to_owned();
                    }
                    uses.push(copy);
                    Slot::Use(uses.len() - 1)
                }
            };
            if let Some(name) = part.name {
                slot_of.insert(name.text, slot);
            }
        }
        let bounds = around(&shapes, &uses);
        ShapeModel {
            name: def.name.text.to_owned(),
            palette: p,
            origin,
            unit: def.unit,
            shapes,
            uses,
            keys,
            bounds,
        }
    }
}
