//! `tree NAME palette=P [seed=] [unit=]` (#29) with `trunk`, `branch` and `leaves`
//! lines: a voxel model grown from a seed.

use super::lex::{Node, Token};
use super::shapes::Options;
use super::{
    Header, MAX_UNIT, MIN_UNIT, ModelDef, Parsed, Parser, decimal, first_error, length,
    no_children, palette_key,
};
use crate::generate::bush::BushSpec;
use crate::generate::tree::{LeafStyle, Leaves, MAX_TIPS, TreeSpec};
use crate::{Error, ErrorCode};

/// A tree as written: its parameters, and the tokens of its keys, looked up in its
/// palette once it is resolved.
pub(crate) struct TreeDef<'a> {
    pub seed: u64,
    /// The keys are 0 until resolved.
    pub spec: TreeSpec,
    /// `None` when the trunk line is missing or malformed: the tree is not made.
    pub trunk_key: Option<Token<'a>>,
    pub branch_key: Option<Token<'a>>,
    /// Each leaf key, a token of one character.
    pub leaf_keys: Vec<Token<'a>>,
    /// `leaves ... wind=` (#36).
    pub wind: Option<f32>,
}

/// The tallest trunk, in voxels.
const MAX_HEIGHT: u32 = 1024;

/// A decimal from `min` to `max`.
fn ranged(token: Token, min: f64, max: f64, what: &str) -> Parsed<f64> {
    match decimal(token.text) {
        Some(v) if (min..=max).contains(&f64::from(v)) => Ok(f64::from(v)),
        Some(_) => Err(token.error(
            ErrorCode::InvalidArgument,
            format!("{what} is {min} to {max}, not `{}`", token.text),
        )),
        None => Err(token.error(
            ErrorCode::Syntax,
            format!(
                "Expected a number such as `2` or `0.5`, not `{}`",
                token.text
            ),
        )),
    }
}

/// A whole number from `min` to `max`.
pub(super) fn whole(token: Token, min: u64, max: u64, what: &str) -> Parsed<u64> {
    token
        .text
        .parse::<u64>()
        .ok()
        .filter(|v| (min..=max).contains(v) && token.text.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| {
            token.error(
                ErrorCode::InvalidArgument,
                format!(
                    "{what} is a whole number from {min} to {max}, not `{}`",
                    token.text
                ),
            )
        })
}

/// A key option: one palette key.
fn key(token: Token) -> Parsed<Token> {
    palette_key(token)?;
    Ok(token)
}

/// Rejects the options of a line not taken.
fn unknown(options: &Options, line: &str, allowed: &str) -> Parsed<()> {
    match options.pairs.first() {
        Some((k, _)) => Err(k.error(
            ErrorCode::Syntax,
            format!(
                "Unknown option `{}` for `{line}`; expected {allowed}",
                k.text
            ),
        )),
        None => Ok(()),
    }
}

impl<'a> Parser<'a, '_> {
    /// `tree NAME palette=P [seed=] [unit=] [ao=on|off]` with `trunk`, `branch` and
    /// `leaves` lines.
    pub(super) fn tree(&mut self, node: &Node<'a>) -> Parsed<()> {
        let mut header = Header::new(node, "tree")?;
        let name = header.name;
        if let Some(extra) = header.args.first() {
            return Err(extra.error(
                ErrorCode::Syntax,
                format!("Unexpected `{}` after the tree's name", extra.text),
            ));
        }
        let palette = header.option("palette").ok_or_else(|| {
            node.line.tokens[node.line.tokens.len() - 1]
                .end_error("Expected `palette=NAME`: the palette of the tree's keys".to_owned())
        });
        let palette = palette.and_then(|p| super::check_name(p).map(|_| p));
        let seed = header
            .option("seed")
            .map(|t| whole(t, 0, u64::MAX, "A seed"))
            .transpose();
        let unit = header
            .option("unit")
            .map(|t| {
                let u = length(t)?;
                if !(MIN_UNIT..=MAX_UNIT).contains(&u) {
                    return Err(t.error(
                        ErrorCode::InvalidArgument,
                        format!(
                            "A voxel's side is 1/65536 to {MAX_UNIT} meters, not `{}`",
                            t.text
                        ),
                    ));
                }
                Ok(u)
            })
            .transpose();
        let ao = header.option("ao").map(super::ao_option).transpose();
        let rest = header.finish("tree", "`palette=`, `seed=`, `unit=` or `ao=`");
        first_error([
            palette.as_ref().err(),
            seed.as_ref().err(),
            unit.as_ref().err(),
            ao.as_ref().err(),
            rest.as_ref().err(),
        ])?;
        let (Ok(palette), Ok(seed), Ok(unit), Ok(ao)) = (palette, seed, unit, ao) else {
            return Err(name.error(ErrorCode::Syntax, "Malformed tree header"));
        };
        let found = self.errors.found();
        let mut spec = TreeSpec {
            height: 0,
            radius: 2.0,
            taper: 0.7,
            segments: 8,
            trunk_key: 0,
            levels: 0,
            count: 3,
            angle: 35.0,
            length: 0.6,
            jitter: 0.0,
            branch_key: 0,
            leaves: None,
        };
        let mut trunk_key = None;
        let mut branch_key = None;
        let mut leaf_keys = Vec::new();
        let mut wind = None;
        let mut seen: Vec<(&str, usize)> = Vec::new();
        for child in &node.children {
            let first = child.line.first();
            let what = first.text;
            if let Some(&(_, line)) = seen.iter().find(|(w, _)| *w == what) {
                self.errors.push(first.error(
                    ErrorCode::DuplicateName,
                    format!("A tree has one `{what}` line, written on line {line} already"),
                ));
                continue;
            }
            let result = match what {
                "trunk" => trunk(child, &mut spec).map(|k| trunk_key = Some(k)),
                "branch" => branch(child, &mut spec).map(|k| branch_key = k),
                "leaves" => leaves(child, &mut spec).map(|(k, w)| {
                    leaf_keys = k;
                    wind = w;
                }),
                other => Err(first.error(
                    ErrorCode::Syntax,
                    format!(
                        "Unexpected `{other}` in a tree; expected `trunk`, `branch` or `leaves`"
                    ),
                )),
            };
            if matches!(what, "trunk" | "branch" | "leaves") {
                seen.push((what, first.pos.line));
            }
            if let Err(e) = result {
                self.errors.push(e);
            }
        }
        // Without a trunk the tree is not made, but its name stays taken, so that a
        // model built on it is not told it is unknown.
        if trunk_key.is_none() && self.errors.found() == found {
            self.errors.push(name.error(
                ErrorCode::Syntax,
                format!("Tree `{}` needs a `trunk height=H key=K` line", name.text),
            ));
        }
        let body_ok = self.errors.found() == found;
        self.models.push(ModelDef {
            name,
            size: [0; 3],
            palette,
            origin: None,
            unit: unit.unwrap_or(1.0 / 16.0),
            levels: Vec::new(),
            body_ok,
            generator: Some(GenDef::Tree(TreeDef {
                seed: seed.unwrap_or(0),
                spec,
                trunk_key,
                branch_key,
                leaf_keys,
                wind,
            })),
            ao: ao.unwrap_or(false),
        });
        self.order.push(super::Def::Voxels(self.models.len() - 1));
        Ok(())
    }
}

/// `trunk height=H [radius=R] [taper=T] [segments=N] key=K`.
fn trunk<'a>(node: &Node<'a>, spec: &mut TreeSpec) -> Parsed<Token<'a>> {
    no_children(node, "`trunk`")?;
    let mut options = Options::new(&node.line.tokens[1..])?;
    let height = options.take("height").ok_or_else(|| {
        node.line
            .first()
            .end_error("Expected `height=`: the trunk's height in voxels".into())
    })?;
    spec.height = whole(height, 1, u64::from(MAX_HEIGHT), "A trunk's height")? as u32;
    if let Some(t) = options.take("radius") {
        spec.radius = ranged(t, 0.5, 64.0, "A trunk's radius")?;
    }
    if let Some(t) = options.take("taper") {
        spec.taper = ranged(t, 0.0, 1.0, "A taper")?;
    }
    if let Some(t) = options.take("segments") {
        spec.segments = whole(t, 3, 64, "A trunk's segments")? as u32;
    }
    let k = options
        .take("key")
        .ok_or_else(|| {
            node.line
                .first()
                .end_error("Expected `key=`: the trunk's key".into())
        })
        .and_then(key)?;
    unknown(
        &options,
        "trunk",
        "`height=`, `radius=`, `taper=`, `segments=` or `key=`",
    )?;
    Ok(k)
}

/// `branch [levels=] [count=] [angle=] [length=] [jitter=] [key=]`.
fn branch<'a>(node: &Node<'a>, spec: &mut TreeSpec) -> Parsed<Option<Token<'a>>> {
    no_children(node, "`branch`")?;
    let mut options = Options::new(&node.line.tokens[1..])?;
    let levels = options.take("levels");
    spec.levels = match levels {
        Some(t) => whole(t, 0, 6, "A tree's branch levels")? as u32,
        None => 2,
    };
    if let Some(t) = options.take("count") {
        spec.count = whole(t, 1, 8, "A branch's count")? as u32;
    }
    let tips = u64::from(spec.count).pow(spec.levels);
    if tips > MAX_TIPS {
        let at = levels.unwrap_or(node.line.first());
        return Err(at.error(
            ErrorCode::LimitExceeded,
            format!(
                "{} branches to the power of {} levels make more tips than the limit of {MAX_TIPS}",
                spec.count, spec.levels
            ),
        ));
    }
    if let Some(t) = options.take("angle") {
        spec.angle = ranged(t, 0.0, 180.0, "A branch's angle in degrees")?;
    }
    if let Some(t) = options.take("length") {
        spec.length = ranged(t, 0.05, 1.0, "A branch's length")?;
    }
    if let Some(t) = options.take("jitter") {
        spec.jitter = ranged(t, 0.0, 180.0, "A branch's jitter in degrees")?;
    }
    let k = options.take("key").map(key).transpose()?;
    unknown(
        &options,
        "branch",
        "`levels=`, `count=`, `angle=`, `length=`, `jitter=` or `key=`",
    )?;
    Ok(k)
}

/// `leaves [style=blob|cards] [size=S] keys=K,K,... [dither=none|bayer2|bayer4]
/// [wind=W]`: the keys, and the wind's weight.
fn leaves<'a>(node: &Node<'a>, spec: &mut TreeSpec) -> Parsed<(Vec<Token<'a>>, Option<f32>)> {
    no_children(node, "`leaves`")?;
    let mut options = Options::new(&node.line.tokens[1..])?;
    let style = match options.take("style") {
        None => LeafStyle::Blob,
        Some(t) => match t.text {
            "blob" => LeafStyle::Blob,
            "cards" => LeafStyle::Cards,
            _ => {
                return Err(t.error(
                    ErrorCode::InvalidArgument,
                    format!("A leaves' style is `blob` or `cards`, not `{}`", t.text),
                ));
            }
        },
    };
    let size = match options.take("size") {
        Some(t) => ranged(t, 2.0, 128.0, "A leaves' size in voxels")?,
        None => 8.0,
    };
    let dither = match options.take("dither") {
        None => 0,
        Some(t) => match t.text {
            "none" => 0,
            "bayer2" => 2,
            "bayer4" => 4,
            _ => {
                return Err(t.error(
                    ErrorCode::InvalidArgument,
                    format!("A dither is `none`, `bayer2` or `bayer4`, not `{}`", t.text),
                ));
            }
        },
    };
    let wind = options.take("wind").map(super::wind_option).transpose()?;
    let list = options.take("keys").ok_or_else(|| {
        node.line
            .first()
            .end_error("Expected `keys=`: the leaves' keys, from the lowest to the highest, such as `keys=g,G`".into())
    })?;
    let mut keys = Vec::new();
    let mut offset = 0;
    for part in list.text.split(',') {
        let token = Token {
            text: part,
            pos: list.at(offset),
        };
        if part.is_empty() {
            return Err(Error::at(
                token.pos,
                ErrorCode::Syntax,
                "Expected a key between commas",
            ));
        }
        keys.push(key(token)?);
        offset += part.chars().count() + 1;
    }
    if keys.len() > 16 {
        return Err(list.error(ErrorCode::InvalidArgument, "Leaves have at most 16 keys"));
    }
    unknown(
        &options,
        "leaves",
        "`style=`, `size=`, `keys=`, `dither=` or `wind=`",
    )?;
    spec.leaves = Some(Leaves {
        style,
        size,
        keys: vec![0; keys.len()],
        dither,
    });
    Ok((keys, wind))
}

/// A generator as written: a tree or a bush.
pub(crate) enum GenDef<'a> {
    Tree(TreeDef<'a>),
    Bush(BushDef<'a>),
}

impl GenDef<'_> {
    /// The directive, for messages.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            GenDef::Tree(_) => "tree",
            GenDef::Bush(_) => "bush",
        }
    }
}

/// A bush as written: its parameters and the tokens of its keys.
pub(crate) struct BushDef<'a> {
    pub seed: u64,
    /// The keys are empty until resolved.
    pub spec: BushSpec,
    pub keys: Vec<Token<'a>>,
    pub flowers: Vec<Token<'a>>,
    /// `wind=` (#36): every key of the bush sways.
    pub wind: Option<f32>,
}

/// `a,b,c`: keys, each one character, from 1 to `max` of them.
fn key_list<'a>(list: Token<'a>, max: usize, what: &str) -> Parsed<Vec<Token<'a>>> {
    let mut keys = Vec::new();
    let mut offset = 0;
    for part in list.text.split(',') {
        let token = Token {
            text: part,
            pos: list.at(offset),
        };
        if part.is_empty() {
            return Err(Error::at(
                token.pos,
                ErrorCode::Syntax,
                "Expected a key between commas",
            ));
        }
        keys.push(key(token)?);
        offset += part.chars().count() + 1;
    }
    if keys.len() > max {
        return Err(list.error(
            ErrorCode::InvalidArgument,
            format!("{what} have at most {max} keys"),
        ));
    }
    Ok(keys)
}

impl<'a> Parser<'a, '_> {
    /// `bush NAME palette=P size=WxDxH keys=... [seed=] [roughness=] [dither=]
    /// [flowers=...] [density=] [unit=] [ao=on|off] [wind=W]` (#30, #36).
    pub(super) fn bush(&mut self, node: &Node<'a>) -> Parsed<()> {
        no_children(node, "a bush")?;
        let mut header = Header::new(node, "bush")?;
        let name = header.name;
        if let Some(extra) = header.args.first() {
            return Err(extra.error(
                ErrorCode::Syntax,
                format!("Unexpected `{}` after the bush's name", extra.text),
            ));
        }
        let last = node.line.tokens[node.line.tokens.len() - 1];
        let palette = header
            .option("palette")
            .ok_or_else(|| {
                last.end_error("Expected `palette=NAME`: the palette of the bush's keys".to_owned())
            })
            .and_then(|p| super::check_name(p).map(|_| p));
        let size = header
            .option("size")
            .ok_or_else(|| last.end_error("Expected `size=WxDxH`, such as `10x7x10`".to_owned()))
            .and_then(|t| super::size::<3>(t, self.limits.max_voxel_side, "10x7x10"));
        let keys = header
            .option("keys")
            .ok_or_else(|| {
                last.end_error(
                    "Expected `keys=`: the bush's keys, from the lowest to the highest, such as `keys=g,G`"
                        .to_owned(),
                )
            })
            .and_then(|t| key_list(t, 16, "Bushes"));
        let seed = header
            .option("seed")
            .map(|t| whole(t, 0, u64::MAX, "A seed"))
            .transpose();
        let roughness = header
            .option("roughness")
            .map(|t| whole(t, 0, 100, "A bush's roughness, in percent,"))
            .transpose();
        let dither = header.option("dither").map(dither).transpose();
        let flowers = header
            .option("flowers")
            .map(|t| key_list(t, 16, "Flowers"))
            .transpose();
        let density = header
            .option("density")
            .map(|t| whole(t, 0, 100, "A density of flowers per 100 surface voxels"))
            .transpose();
        let unit = header.option("unit").map(voxel_unit).transpose();
        let ao = header.option("ao").map(super::ao_option).transpose();
        let wind = header.option("wind").map(super::wind_option).transpose();
        let rest = header.finish(
            "bush",
            "`palette=`, `size=`, `keys=`, `seed=`, `roughness=`, `dither=`, `flowers=`, `density=`, `unit=`, `ao=` or `wind=`",
        );
        first_error([
            palette.as_ref().err(),
            size.as_ref().err(),
            keys.as_ref().err(),
            seed.as_ref().err(),
            roughness.as_ref().err(),
            dither.as_ref().err(),
            flowers.as_ref().err(),
            density.as_ref().err(),
            unit.as_ref().err(),
            ao.as_ref().err(),
            wind.as_ref().err(),
            rest.as_ref().err(),
        ])?;
        let (
            Ok(palette),
            Ok(size),
            Ok(keys),
            Ok(seed),
            Ok(roughness),
            Ok(dither),
            Ok(flowers),
            Ok(density),
            Ok(unit),
            Ok(ao),
            Ok(wind),
        ) = (
            palette, size, keys, seed, roughness, dither, flowers, density, unit, ao, wind,
        )
        else {
            return Err(name.error(ErrorCode::Syntax, "Malformed bush"));
        };
        self.models.push(ModelDef {
            name,
            size: [0; 3],
            palette,
            origin: None,
            unit: unit.unwrap_or(1.0 / 16.0),
            levels: Vec::new(),
            body_ok: true,
            generator: Some(GenDef::Bush(BushDef {
                seed: seed.unwrap_or(0),
                spec: BushSpec {
                    size,
                    keys: Vec::new(),
                    dither: dither.unwrap_or(0),
                    roughness: roughness.unwrap_or(35) as u32,
                    flowers: Vec::new(),
                    density: density.unwrap_or(10) as u32,
                },
                keys,
                flowers: flowers.unwrap_or_default(),
                wind,
            })),
            ao: ao.unwrap_or(false),
        });
        self.order.push(super::Def::Voxels(self.models.len() - 1));
        Ok(())
    }
}

/// `dither=none|bayer2|bayer4`: the side of the Bayer matrix, or 0.
fn dither(t: Token) -> Parsed<u32> {
    match t.text {
        "none" => Ok(0),
        "bayer2" => Ok(2),
        "bayer4" => Ok(4),
        _ => Err(t.error(
            ErrorCode::InvalidArgument,
            format!("A dither is `none`, `bayer2` or `bayer4`, not `{}`", t.text),
        )),
    }
}

/// `unit=`: a voxel's side in meters.
fn voxel_unit(t: Token) -> Parsed<f32> {
    let u = length(t)?;
    if !(MIN_UNIT..=MAX_UNIT).contains(&u) {
        return Err(t.error(
            ErrorCode::InvalidArgument,
            format!(
                "A voxel's side is 1/65536 to {MAX_UNIT} meters, not `{}`",
                t.text
            ),
        ));
    }
    Ok(u)
}
