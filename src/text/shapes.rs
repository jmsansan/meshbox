//! `model NAME palette=P [unit=U] [origin=x,y,z]` and its primitive lines (#18).

use super::lex::{Node, Token};
use super::{
    Header, MAX_ORIGIN, MAX_UNIT, MIN_UNIT, Parsed, Parser, check_name, decimal, first_error,
    length, no_children, vector,
};
use crate::primitive::{Group, Kind, MAX_SEGMENTS, MIN_RINGS, MIN_SEGMENTS};
use crate::{Error, ErrorCode};

/// The most primitives in one model.
pub(crate) const MAX_SHAPES: usize = 4096;

const KINDS: &str = "`box`, `wedge`, `prism`, `cylinder`, `cone`, `sphere` or `plane`";

/// A model of primitives as written, before its keys are looked up in its palette.
pub(crate) struct ShapeModelDef<'a> {
    pub name: Token<'a>,
    pub palette: Token<'a>,
    pub origin: Option<[f32; 3]>,
    pub unit: f32,
    pub shapes: Vec<ShapeDef<'a>>,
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
        let mut shapes = Vec::new();
        for child in &node.children {
            if shapes.len() == MAX_SHAPES {
                self.errors.push(child.line.first().error(
                    ErrorCode::LimitExceeded,
                    format!("A model has at most {MAX_SHAPES} primitives"),
                ));
                break;
            }
            match shape(child) {
                Ok(s) => shapes.push(s),
                Err(e) => self.errors.push(e),
            }
        }
        self.shape_models.push(ShapeModelDef {
            name,
            palette,
            origin,
            unit: unit.unwrap_or(1.0 / 16.0),
            shapes,
        });
        self.order.push((true, self.shape_models.len() - 1));
        Ok(())
    }
}

/// One primitive line.
fn shape<'a>(node: &Node<'a>) -> Parsed<ShapeDef<'a>> {
    no_children(node, "a primitive")?;
    let tokens = &node.line.tokens;
    let keyword = tokens[0];
    let mut options = Options::new(&tokens[1..])?;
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
        .map(|t| {
            let v = vector(t)?;
            if v.iter().any(|c| c.abs() > MAX_ORIGIN) {
                return Err(t.error(
                    ErrorCode::InvalidArgument,
                    format!("A place is within {MAX_ORIGIN} units on each axis"),
                ));
            }
            Ok(v)
        })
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
        allowed.push_str("`at=`, `key=`");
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
