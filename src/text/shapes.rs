//! `model NAME palette=P [unit=U] [origin=x,y,z]` and its parts: primitives (#18),
//! models used in it and mirrored copies (#19).

use std::collections::{HashMap, HashSet};

use super::derive::{self, Built, Context, Modifier};
use super::grid::{self, Grid};
use super::lex::{Node, Token};
use super::{
    Def, Header, MAX_ORIGIN, MAX_UNIT, MIN_UNIT, Parsed, Parser, check_name, decimal, duplicate,
    first_error, length, no_children, vector,
};
use crate::document::Entry;
use crate::model::use_bounds;
use crate::palette::Palette;
use crate::primitive::{
    Group, Kind, MAX_SEGMENTS, MIN_RINGS, MIN_SEGMENTS, Place, Shape, ShapeModel, ShapePivot, Use,
    bounds, union,
};
use crate::transform::Transform;
use crate::voxel::VoxelModel;
use crate::{Error, ErrorCode, Position};

/// The most parts in one model.
pub(crate) const MAX_SHAPES: usize = 4096;

/// The largest scale of a part along an axis.
pub(super) const MAX_SCALE: f32 = 1024.0;
/// The smallest scale of a part along an axis.
pub(super) const MIN_SCALE: f32 = 1.0 / 1024.0;

const KINDS: &str = "`box`, `wedge`, `prism`, `cylinder`, `cone`, `sphere`, `plane` or `rock`";

/// A model of primitives as written, before its keys are looked up in its palette.
pub(crate) struct ShapeModelDef<'a> {
    pub name: Token<'a>,
    pub palette: Token<'a>,
    pub origin: Option<[f32; 3]>,
    pub unit: f32,
    pub parts: Vec<PartDef<'a>>,
    /// `normals=smooth`: the parts' default.
    pub smooth: bool,
    /// `crease=`: the parts' default crease, in degrees.
    pub crease: u32,
    /// Whether it is a `rock` model (#30), whose rocks make variants.
    pub rock: bool,
}

/// A line of a model: a part, named or not.
pub(crate) struct PartDef<'a> {
    pub name: Option<Token<'a>>,
    pub what: What<'a>,
    /// `pivot=x,y,z`, from the part's place, in the model's units (#38).
    pub pivot: Option<[f32; 3]>,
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
    /// `normals=`: `Some(true)` for smooth, `Some(false)` for flat.
    pub smooth: Option<bool>,
    /// `crease=` in degrees, and its value's token.
    pub crease: Option<(u32, Token<'a>)>,
    /// `wind=` (#36).
    pub wind: Option<f32>,
}

/// The default crease of smooth normals, in degrees.
const CREASE: u32 = 45;

/// `normals=flat` or `normals=smooth`.
fn normals(token: Token) -> Parsed<bool> {
    match token.text {
        "flat" => Ok(false),
        "smooth" => Ok(true),
        other => Err(token.error(
            ErrorCode::InvalidArgument,
            format!("Normals are `flat` or `smooth`, not `{other}`"),
        )),
    }
}

/// `crease=DEGREES`, from 0 to 180.
fn crease(token: Token) -> Parsed<u32> {
    count(token, 0, 180, "Creases, in degrees,")
}

/// Options of a primitive line: `key=value` words after the kind.
pub(super) struct Options<'a> {
    pub(super) pairs: Vec<(Token<'a>, Token<'a>)>,
}

impl<'a> Options<'a> {
    pub(super) fn new(tokens: &[Token<'a>]) -> Parsed<Self> {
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

    pub(super) fn take(&mut self, key: &str) -> Option<Token<'a>> {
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

/// The smallest size of a primitive, in units: at any place within the bounds, its
/// two sides stay apart in `f32`.
const MIN_EXTENT: f32 = 1.0 / 64.0;

/// A decimal from [`MIN_EXTENT`] to [`MAX_ORIGIN`] units.
fn extent(token: Token) -> Parsed<f32> {
    match decimal(token.text) {
        Some(v) if (MIN_EXTENT..=MAX_ORIGIN).contains(&v) => Ok(v),
        Some(_) => Err(token.error(
            ErrorCode::InvalidArgument,
            format!("A size is 1/64 to {MAX_ORIGIN} units, not `{}`", token.text),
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
        let smooth = header.option("normals").map(normals).transpose();
        let crease_token = header.option("crease");
        let creased = crease_token.map(crease).transpose();
        let rest = header.finish(
            "model",
            "`palette=`, `origin=`, `unit=`, `normals=` or `crease=`",
        );
        let first = first_error([
            palette.as_ref().err(),
            origin.as_ref().err(),
            unit.as_ref().err(),
            smooth.as_ref().err(),
            creased.as_ref().err(),
            rest.as_ref().err(),
        ]);
        let (Ok(smooth), Ok(creased)) = (smooth, creased) else {
            return Err(first
                .err()
                .unwrap_or_else(|| name.error(ErrorCode::Syntax, "Malformed model header")));
        };
        let smooth = smooth.unwrap_or(false);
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
                Ok(p) => {
                    // A crease shapes smooth normals only.
                    if let What::Shape { shape, .. } = &p.what {
                        if let Some((_, t)) = shape.crease {
                            if !shape.smooth.unwrap_or(smooth) {
                                self.errors.push(t.error(
                                    ErrorCode::InvalidArgument,
                                    "`crease=` applies to smooth normals: add `normals=smooth`",
                                ));
                            }
                        }
                    }
                    parts.push(p);
                }
                Err(e) => self.errors.push(e),
            }
        }
        // A model's crease shapes smooth normals only: some primitive must have them.
        if let Some(t) = crease_token {
            let any_smooth = parts.iter().any(
                |p| matches!(&p.what, What::Shape { shape, .. } if shape.smooth.unwrap_or(smooth)),
            );
            if !any_smooth {
                self.errors.push(t.error(
                    ErrorCode::InvalidArgument,
                    "`crease=` applies to smooth normals: add `normals=smooth`",
                ));
            }
        }
        self.shape_models.push(ShapeModelDef {
            name,
            palette,
            origin,
            unit: unit.unwrap_or(1.0 / 16.0),
            parts,
            smooth,
            crease: creased.unwrap_or(CREASE),
            rock: false,
        });
        self.order.push(Def::Shapes(self.shape_models.len() - 1));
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
            let (what, pivot) = body(node, &tokens[2..])?;
            Ok(PartDef {
                name: Some(name),
                what,
                pivot: pivot.map(|(p, _)| p),
            })
        }
        _ => {
            let (what, pivot) = body(node, tokens)?;
            if let Some((_, t)) = pivot {
                return Err(t.error(
                    ErrorCode::Syntax,
                    "Only a named part has a pivot: write `part NAME ... pivot=x,y,z`",
                ));
            }
            Ok(PartDef {
                name: None,
                what,
                pivot: None,
            })
        }
    }
}

/// A pivot and the option that gives it.
type Pivot<'a> = Option<([f32; 3], Token<'a>)>;

/// A part's words after its name: a primitive's kind and options, or options with
/// `use=`; and its `pivot=`.
fn body<'a>(node: &Node<'a>, tokens: &[Token<'a>]) -> Parsed<(What<'a>, Pivot<'a>)> {
    let pivot_of = |options: &mut Options<'a>| -> Parsed<Pivot<'a>> {
        match options.take("pivot") {
            Some(t) => Ok(Some((place(t)?, t))),
            None => Ok(None),
        }
    };
    if tokens[0].text.contains('=') {
        let mut options = Options::new(tokens)?;
        let pivot = pivot_of(&mut options)?;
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
                    "Unknown option `{}` for a part that uses a model; expected `use=`, `at=`, `rotate=`, `scale=` or `pivot=`",
                    k.text
                ),
            ));
        }
        return Ok((
            What::Use {
                model,
                at,
                rotate,
                scale,
            },
            pivot,
        ));
    }
    let mut options = Options::new(&tokens[1..])?;
    let pivot = pivot_of(&mut options)?;
    let (rotate, scale) = turned(&mut options)?;
    let shape = shape(node, tokens[0], options)?;
    Ok((
        What::Shape {
            shape: Box::new(shape),
            rotate,
            scale,
        },
        pivot,
    ))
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
        pivot: None,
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
            Some(v) if (MIN_SCALE..=MAX_SCALE).contains(&v) => values.push(v),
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
                    format!("A scale is 1/1024 to {MAX_SCALE}, not `{part}`"),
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
        "rock" => {
            let size = options.required("size", node, "the rock's size, such as `12x8x10`")?;
            let size = extents::<3>(size, "12x8x10")?;
            let seed = match options.take("seed") {
                Some(t) => t
                    .text
                    .parse::<u64>()
                    .ok()
                    .filter(|_| t.text.bytes().all(|b| b.is_ascii_digit()))
                    .ok_or_else(|| {
                        t.error(
                            ErrorCode::InvalidArgument,
                            format!(
                                "A seed is a whole number from 0 to 2^64 - 1, not `{}`",
                                t.text
                            ),
                        )
                    })?,
                None => 0,
            };
            let roughness = options
                .take("roughness")
                .map(|t| count(t, 0, 60, "Roughness, in percent,"))
                .transpose()?
                .unwrap_or(40);
            let facets = match options.take("facets") {
                None => 1,
                Some(t) => match t.text {
                    "low" => 1,
                    "medium" => 2,
                    _ => {
                        return Err(t.error(
                            ErrorCode::InvalidArgument,
                            format!("Facets are `low` or `medium`, not `{}`", t.text),
                        ));
                    }
                },
            };
            Kind::Rock {
                size,
                seed,
                roughness,
                facets,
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
    // A rock may take `keys=` instead: shaded from its bottom to its top.
    let shades = match kind {
        Kind::Rock { .. } => options.take("keys").map(shade_keys).transpose()?,
        _ => None,
    };
    let key = match &shades {
        Some(list) => list[0],
        None => options.required("key", node, "the palette key of the whole shape")?,
    };
    let groups = kind.groups();
    let sides = options.take("sides");
    let mut keys = [key; 7];
    if let Some(list) = &shades {
        // One key: all; two: bottom and sides, then top; three: bottom, sides, top.
        let last = list[list.len() - 1];
        for (i, g) in Group::ALL.iter().enumerate() {
            match g {
                Group::Top => keys[i] = last,
                Group::Sides if list.len() == 3 => keys[i] = list[1],
                _ => {}
            }
        }
    }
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
    let smooth = options.take("normals").map(normals).transpose()?;
    let wind = options.take("wind").map(super::wind_option).transpose()?;
    let creased = options
        .take("crease")
        .map(|t| crease(t).map(|c| (c, t)))
        .transpose()?;
    if let Some((k, _)) = options.pairs.first() {
        let mut allowed = match kind {
            Kind::Box(_) | Kind::Wedge(_) | Kind::Prism(_) | Kind::Plane(_) => "`size=`, ",
            Kind::Sphere { .. } => "`radius=`, `segments=`, `rings=`, ",
            Kind::Rock { .. } => "`size=`, `seed=`, `roughness=`, `facets=`, `keys=`, ",
            _ => "`radius=`, `height=`, `segments=`, ",
        }
        .to_owned();
        allowed.push_str("`at=`, `rotate=`, `scale=`, `key=`, `normals=`, `crease=`, `wind=`");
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
    Ok(ShapeDef {
        kind,
        at,
        keys,
        smooth,
        crease: creased,
        wind,
    })
}

/// The error for a key not in the palette, at its place.
pub(crate) fn unknown_key(token: Token, palette: &str) -> Error {
    token.error(
        ErrorCode::UnknownName,
        format!("Key `{}` is not in palette `{palette}`", token.text),
    )
}

/// An edge of the graph of models: the model a definition is built on, the token
/// that names it, and whether through `use=` (or else as a derivation's source).
type Edge<'a> = (usize, Token<'a>, bool);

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
    /// Resolves the models of primitives and the derived models, after the voxel
    /// models written out (`voxel_models`, by definition): their keys, the models they
    /// are built on, and then each model after those. Returns the voxel models and the
    /// models of primitives kept, each kind in definition order, and every model kept
    /// in definition order.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_models(
        &mut self,
        index: &HashMap<&str, usize>,
        palettes: &[Palette],
        written: &HashSet<&str>,
        repeated: &HashSet<Def>,
        mut voxel_models: Vec<Option<VoxelModel>>,
        grids: &HashMap<&str, Option<Grid>>,
        terrains: &[bool],
    ) -> (Vec<VoxelModel>, Vec<ShapeModel>, Vec<Entry>) {
        // Every definition is a node, numbered in definition order.
        let order = self.order.clone();
        let count = order.len();
        let mut by_name: HashMap<&str, usize> = HashMap::new();
        for (n, &def) in order.iter().enumerate() {
            if !repeated.contains(&def) && !matches!(def, Def::Terrain(_)) {
                by_name.insert(self.def_name(def).text, n);
            }
        }
        // Terrains share the names of models, but no model is built on one.
        let terrain_names: HashSet<&str> = order
            .iter()
            .filter(|d| matches!(d, Def::Terrain(_)) && !repeated.contains(d))
            .map(|&d| self.def_name(d).text)
            .collect();
        let unknown = |token: Token, what: &str| {
            let message = if terrain_names.contains(token.text) {
                format!("`{}` is a terrain, which a model cannot {what}", token.text)
            } else {
                format!("Unknown model `{}`", token.text)
            };
            token.error(ErrorCode::UnknownName, message)
        };
        let mut palette_of = vec![0usize; count];
        let mut edges: Vec<Vec<Edge<'a>>> = vec![Vec::new(); count];
        let mut ok = vec![false; count];
        for (n, &node) in order.iter().enumerate() {
            if repeated.contains(&node) {
                continue;
            }
            let d = match node {
                Def::Voxels(i) => {
                    ok[n] = voxel_models[i].is_some();
                    continue;
                }
                Def::Derived(i) => {
                    let def = &self.derived[i];
                    let mut good = true;
                    match (def.grid.is_some(), by_name.get(def.source.text)) {
                        (true, _) => match grids.get(def.source.text) {
                            Some(Some(_)) => {}
                            // A grid with errors has them reported already.
                            Some(None) => good = false,
                            None => {
                                self.errors.push(def.source.error(
                                    ErrorCode::UnknownName,
                                    format!("Unknown grid `{}`", def.source.text),
                                ));
                                good = false;
                            }
                        },
                        (false, Some(&j)) => edges[n].push((j, def.source, false)),
                        (false, None) => {
                            self.errors.push(unknown(def.source, "derive from"));
                            good = false;
                        }
                    }
                    for (_, m) in &def.modifiers {
                        if let Modifier::Recolor(p) = m {
                            if !index.contains_key(p.text) {
                                // A palette with errors of its own has them reported.
                                if !written.contains(p.text) {
                                    self.errors.push(p.error(
                                        ErrorCode::UnknownName,
                                        format!("Unknown palette `{}`", p.text),
                                    ));
                                }
                                good = false;
                            }
                        }
                    }
                    ok[n] = good;
                    continue;
                }
                Def::Terrain(_) => continue,
                Def::Shapes(d) => d,
            };
            let def = &self.shape_models[d];
            let mut good = true;
            match index.get(def.palette.text) {
                Some(&p) => {
                    palette_of[n] = p;
                    for part in &def.parts {
                        let What::Shape { shape, .. } = &part.what else {
                            continue;
                        };
                        for t in face_keys(shape) {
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
                            self.errors.push(unknown(*model, "use"));
                            good = false;
                        }
                        Some(&j) => edges[n].push((j, *model, true)),
                    }
                }
            }
            ok[n] = good;
        }

        // Each model after the models it is built on; a cycle or a chain too deep
        // fails, and so do the models built on a failed one.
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
                    let (j, token, used) = edges[i][k];
                    match state[j] {
                        NEW => {
                            state[j] = OPEN;
                            stack.push((j, 0));
                        }
                        OPEN => {
                            let name = self.def_name(order[j]).text;
                            let message = if used {
                                format!("Model `{name}` uses itself through `use=`")
                            } else {
                                format!("Model `{name}` derives from itself")
                            };
                            self.errors.push(token.error(ErrorCode::Cycle, message));
                            state[i] = FAILED;
                        }
                        FAILED => state[i] = FAILED,
                        _ => {}
                    }
                    continue;
                }
                stack.pop();
                if state[i] == OPEN {
                    depth[i] = 1 + edges[i].iter().map(|e| depth[e.0]).max().unwrap_or(0);
                    if depth[i] > self.limits.max_nesting {
                        let name = self.def_name(order[i]);
                        let what = match order[i] {
                            Def::Derived(_) => "is built on models",
                            _ => "nests the models it uses",
                        };
                        self.errors.push(name.error(
                            ErrorCode::LimitExceeded,
                            format!(
                                "Model `{}` {what} more than the limit of {} deep",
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

        // Built in `topo` order; a model built on one that failed fails silently.
        let mut built: Vec<Built> = (0..count).map(|_| Built::Failed).collect();
        let mut ctx = Context {
            palettes,
            index,
            limits: self.limits,
            voxels: self.voxels,
            parts: 0,
        };
        for n in topo {
            if edges[n].iter().any(|e| matches!(built[e.0], Built::Failed)) {
                continue;
            }
            built[n] = match order[n] {
                Def::Voxels(i) => voxel_models[i].take().map_or(Built::Failed, Built::Voxels),
                Def::Terrain(_) => Built::Failed,
                Def::Shapes(d) => {
                    let m = self.build_shape_model(d, &edges[n], palette_of[n], palettes, &built);
                    // Scales nested deep enough leave `f32`: such a model is refused here,
                    // before its box, its origin or its glb matrices are used.
                    if fits_f32(&m) {
                        Built::Shapes(m)
                    } else {
                        let name = self.shape_models[d].name;
                        self.errors.push(name.error(
                            ErrorCode::LimitExceeded,
                            format!(
                                "Model `{}` is too large: the models it uses are scaled past what `f32` holds",
                                name.text
                            ),
                        ));
                        Built::Failed
                    }
                }
                Def::Derived(d) => {
                    let def = &self.derived[d];
                    let made = match def.grid {
                        Some((token, how)) => match grids.get(def.source.text) {
                            Some(Some(g)) => grid::make(g, how, def.name.text, token, &ctx),
                            _ => Ok(Built::Failed),
                        },
                        None => Ok(Built::Failed),
                    };
                    let applied = made.and_then(|made| {
                        let source = match def.grid {
                            Some(_) => std::borrow::Cow::Owned(made),
                            None => std::borrow::Cow::Borrowed(&built[edges[n][0].0]),
                        };
                        derive::apply(def, source, &mut ctx)
                    });
                    match applied {
                        Ok(Built::Shapes(m)) if !fits_f32(&m) => {
                            ctx.parts = ctx.parts.saturating_sub(m.shapes.len() + m.uses.len());
                            self.errors.push(def.name.error(
                                ErrorCode::LimitExceeded,
                                format!(
                                    "Model `{}` is too large: its parts leave what `f32` holds",
                                    def.name.text
                                ),
                            ));
                            Built::Failed
                        }
                        Ok(b) => b,
                        Err(e) => {
                            self.errors.push(e);
                            Built::Failed
                        }
                    }
                }
            };
        }
        self.voxels = ctx.voxels;

        // Kept models are numbered in definition order, each kind apart; the parts
        // that use a model then refer to it by that number.
        let mut entry_of: Vec<Option<Entry>> = vec![None; count];
        let mut voxels = Vec::new();
        let mut shapes = Vec::new();
        for (n, b) in built.into_iter().enumerate() {
            match b {
                Built::Failed => {}
                Built::Voxels(m) => {
                    entry_of[n] = Some(Entry::Voxels(voxels.len()));
                    voxels.push(m);
                }
                Built::Shapes(m) => {
                    entry_of[n] = Some(Entry::Shapes(shapes.len()));
                    shapes.push(m);
                }
            }
        }
        // Terrains take their places among the models, numbered apart.
        let mut kept_terrains = 0;
        for (n, def) in order.iter().enumerate() {
            if let Def::Terrain(i) = *def {
                if terrains[i] {
                    entry_of[n] = Some(Entry::Terrain(kept_terrains));
                    kept_terrains += 1;
                }
            }
        }
        for m in &mut shapes {
            for u in &mut m.uses {
                if let Entry::Shapes(node) = u.model {
                    u.model = entry_of[node].unwrap_or(u.model);
                }
            }
        }
        (voxels, shapes, entry_of.into_iter().flatten().collect())
    }

    /// The model of primitives of definition `d`, whose parts use the models of
    /// `edges` in order, once those are in `built`. Its uses refer to those models by
    /// their node, as `Entry::Shapes(node)`, until the models kept are numbered.
    fn build_shape_model(
        &self,
        d: usize,
        edges: &[Edge<'a>],
        p: usize,
        palettes: &[Palette],
        built: &[Built],
    ) -> ShapeModel {
        let def = &self.shape_models[d];
        let palette = &palettes[p];
        // The keys the shapes use, in palette order, each once.
        let mut used = vec![false; palette.keys.len()];
        for part in &def.parts {
            if let What::Shape { shape, .. } = &part.what {
                for t in face_keys(shape) {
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
        let (mut shape_lines, mut use_lines) = (Vec::new(), Vec::new());
        // Each shape's pivot and part name, if it has one, beside `shapes`.
        let mut shape_pivots: Vec<Option<(String, [f32; 3])>> = Vec::new();
        let add = |a: [f32; 3], b: [f32; 3]| [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
        for (line, part) in def.parts.iter().enumerate() {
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
                        smooth: shape
                            .smooth
                            .unwrap_or(def.smooth)
                            .then(|| shape.crease.map_or(def.crease, |(c, _)| c)),
                        wind: shape.wind,
                    });
                    shape_lines.push(line);
                    shape_pivots.push(
                        part.pivot
                            .zip(part.name)
                            .map(|(p, n)| (n.text.to_owned(), add(shape.at, p))),
                    );
                    Slot::Shape(shapes.len() - 1)
                }
                What::Use {
                    model,
                    at,
                    rotate,
                    scale,
                } => {
                    let entry = Entry::Shapes(edges[edge].0);
                    edge += 1;
                    uses.push(Use {
                        name: part.name.map_or(model.text, |n| n.text).to_owned(),
                        model: entry,
                        at: *at,
                        transform: Transform::new(*rotate, *scale),
                        pivot: part.pivot.map(|p| add(*at, p)),
                    });
                    use_lines.push(line);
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
            let node = match u.model {
                Entry::Shapes(n) | Entry::Voxels(n) | Entry::Terrain(n) => n,
            };
            let (inner, origin, unit) = match &built[node] {
                Built::Voxels(m) => {
                    let [w, depth, h] = m.size.map(|s| s as f32);
                    (([0.0; 3], [w, h, depth]), m.origin, m.unit)
                }
                Built::Shapes(m) => (m.bounds, m.origin, m.unit),
                Built::Failed => (([0.0; 3], [0.0; 3]), [0.0; 3], def.unit),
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
        for (line, part) in def.parts.iter().enumerate() {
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
                    shape_lines.push(line);
                    // A mirrored copy pivots about the mirrored point, under its own name.
                    let pivot = shape_pivots[s].as_ref().map(|(n, p)| {
                        (
                            part.name.map_or(n.clone(), |t| t.text.to_owned()),
                            reflect(*p, *axis),
                        )
                    });
                    shape_pivots.push(pivot);
                    Slot::Shape(shapes.len() - 1)
                }
                Slot::Use(u) => {
                    let mut copy = uses[u].clone();
                    copy.at = reflect(copy.at, *axis);
                    copy.pivot = copy.pivot.map(|p| reflect(p, *axis));
                    copy.transform = copy.transform.mirrored(*axis);
                    if let Some(name) = part.name {
                        copy.name = name.text.to_owned();
                    }
                    uses.push(copy);
                    use_lines.push(line);
                    Slot::Use(uses.len() - 1)
                }
            };
            if let Some(name) = part.name {
                slot_of.insert(name.text, slot);
            }
        }
        // Mirrored copies take the place of their line, so that translucent parts keep
        // the order they are written in.
        let shape_pivots = in_order(shape_pivots, &shape_lines);
        let pivots = shape_pivots
            .into_iter()
            .enumerate()
            .filter_map(|(shape, p)| p.map(|(name, point)| ShapePivot { shape, name, point }))
            .collect();
        let shapes = in_order(shapes, &shape_lines);
        let uses = in_order(uses, &use_lines);
        let bounds = around(&shapes, &uses);
        ShapeModel {
            name: def.name.text.to_owned(),
            palette: p,
            origin,
            unit: def.unit,
            shapes,
            uses,
            pivots,
            keys,
            bounds,
        }
    }
}

/// The keys of the groups a shape's faces are made in, each place in the text once:
/// a key that only a group of another kind would take colors nothing.
fn face_keys<'a>(shape: &ShapeDef<'a>) -> Vec<Token<'a>> {
    let mut out: Vec<Token<'a>> = Vec::new();
    for g in shape.kind.face_groups() {
        let index = Group::ALL.iter().position(|a| a == g).unwrap_or(0);
        let t = shape.keys[index];
        if !out.iter().any(|o| o.pos == t.pos) {
            out.push(t);
        }
    }
    out
}

/// `items` sorted by the line each came from, stably.
fn in_order<T>(items: Vec<T>, lines: &[usize]) -> Vec<T> {
    let mut paired: Vec<(usize, T)> = lines.iter().copied().zip(items).collect();
    paired.sort_by_key(|(line, _)| *line);
    paired.into_iter().map(|(_, item)| item).collect()
}

/// Whether a model of primitives stays within `f32` in units and in meters: its box,
/// its origin, its box measured from the origin in meters, and each used model's
/// place in meters, which its glb matrix holds.
fn fits_f32(m: &ShapeModel) -> bool {
    let finite = |v: [f32; 3]| v.iter().all(|c| c.is_finite());
    let meters = |p: [f32; 3]| [0, 1, 2].map(|i| (p[i] - m.origin[i]) * m.unit);
    finite(m.bounds.0)
        && finite(m.bounds.1)
        && finite(m.origin)
        && finite(meters(m.bounds.0))
        && finite(meters(m.bounds.1))
        && m.uses
            .iter()
            .all(|u| finite(meters(u.at)) && u.transform.linear.iter().all(|r| finite(*r)))
}

/// A rock's `keys=a,b[,c]`: one to three keys, from the faces that look down to those
/// that look up.
fn shade_keys(token: Token) -> Parsed<Vec<Token>> {
    let mut keys = Vec::new();
    let mut offset = 0;
    for part in token.text.split(',') {
        let t = Token {
            text: part,
            pos: token.at(offset),
        };
        if part.chars().count() != 1 {
            return Err(t.error(
                ErrorCode::Syntax,
                format!("A key is one character, not `{part}`"),
            ));
        }
        keys.push(t);
        offset += part.chars().count() + 1;
    }
    if keys.len() > 3 {
        return Err(token.error(
            ErrorCode::InvalidArgument,
            "A rock has one to three keys: its bottom, its sides and its top",
        ));
    }
    Ok(keys)
}

impl<'a> Parser<'a, '_> {
    /// `rock NAME palette=P [unit=] [origin=] size=WxDxH [seed=] [roughness=] [facets=]
    /// keys=...` (#30): a model of one rock, its options those of the `rock` primitive.
    pub(super) fn rock_model(&mut self, node: &Node<'a>) -> Parsed<()> {
        no_children(node, "a rock")?;
        let tokens = &node.line.tokens;
        let name = *tokens
            .get(1)
            .ok_or_else(|| tokens[0].end_error("Expected a name for the rock".to_owned()))?;
        check_name(name)?;
        // The model's options; the rest are the primitive's.
        let mut shape_tokens = vec![tokens[0]];
        let (mut palette, mut unit, mut origin) = (None, None, None);
        if let Some(extra) = tokens.get(super::MAX_OPTIONS + 2) {
            return Err(extra.error(
                ErrorCode::Syntax,
                format!("More than {} options", super::MAX_OPTIONS),
            ));
        }
        for &t in &tokens[2..] {
            if let Some(key @ ("palette" | "unit" | "origin")) =
                t.text.split_once('=').map(|(k, _)| k)
            {
                let given = match key {
                    "palette" => palette.is_some(),
                    "unit" => unit.is_some(),
                    _ => origin.is_some(),
                };
                if given {
                    return Err(
                        t.error(ErrorCode::Syntax, format!("Option `{key}` is given twice"))
                    );
                }
            }
            let value = |key: &str| Token {
                text: &t.text[key.len() + 1..],
                pos: t.at(key.chars().count() + 1),
            };
            match t.text.split_once('=').map(|(k, _)| k) {
                Some("palette") if palette.is_none() => palette = Some(value("palette")),
                Some("unit") if unit.is_none() => unit = Some(value("unit")),
                Some("origin") if origin.is_none() => origin = Some(value("origin")),
                _ => shape_tokens.push(t),
            }
        }
        let palette = palette.ok_or_else(|| {
            tokens[tokens.len() - 1]
                .end_error("Expected `palette=NAME`: the palette of the rock's keys".to_owned())
        })?;
        check_name(palette)?;
        let unit = match unit {
            Some(t) => {
                let u = length(t)?;
                if !(MIN_UNIT..=MAX_UNIT).contains(&u) {
                    return Err(t.error(
                        ErrorCode::InvalidArgument,
                        format!("A unit is 1/65536 to {MAX_UNIT} meters, not `{}`", t.text),
                    ));
                }
                u
            }
            None => 1.0 / 16.0,
        };
        let origin = match origin {
            Some(t) => {
                let v = vector(t)?;
                if v.iter().any(|c| c.abs() > MAX_ORIGIN) {
                    return Err(t.error(
                        ErrorCode::InvalidArgument,
                        format!("An origin is within {MAX_ORIGIN} units on each axis"),
                    ));
                }
                Some(v)
            }
            None => None,
        };
        let (what, pivot) = body(node, &shape_tokens)?;
        if let Some((_, t)) = pivot {
            return Err(t.error(
                ErrorCode::Syntax,
                "A rock model has no parts to pivot; use the rock in a model's named part",
            ));
        }
        self.shape_models.push(ShapeModelDef {
            name,
            palette,
            origin,
            unit,
            parts: vec![PartDef {
                name: None,
                what,
                pivot: None,
            }],
            smooth: false,
            crease: CREASE,
            rock: true,
        });
        self.order.push(Def::Shapes(self.shape_models.len() - 1));
        Ok(())
    }
}
