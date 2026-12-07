//! `scatter` (#31): instances of models over a terrain.

use std::collections::HashMap;

use super::lex::{Node, Token};
use super::{Header, Parsed, Parser, check_name, decimal, duplicate, no_children};
use crate::document::Document;
use crate::scatter::{
    self, Budget, Instancing, MAX_DARTS, MAX_INSTANCES, MAX_TESTS, Place, Scatter, TooMany,
};
use crate::{Error, ErrorCode};

/// The largest spacing, `near=` distance or height, in meters.
const MAX_METERS: f64 = 65536.0;
/// The most `place` lines a scatter has.
const MAX_PLACES: usize = 64;

/// A scatter as written, before its names are looked up.
pub(super) struct ScatterDef<'a> {
    name: Token<'a>,
    on: Token<'a>,
    seed: u64,
    instancing: Instancing,
    places: Vec<PlaceDef<'a>>,
}

/// A `place` line as written.
struct PlaceDef<'a> {
    keyword: Token<'a>,
    model: Token<'a>,
    variants: Option<(u32, Token<'a>)>,
    spacing: f64,
    density: f64,
    slope: Option<f64>,
    height: Option<(f64, f64)>,
    avoid: Vec<(char, Token<'a>)>,
    near: Option<(Token<'a>, f64)>,
    rotate: bool,
    scale: Option<(f64, f64)>,
    /// The `mask` line and its rows.
    mask: Option<(Token<'a>, Vec<Token<'a>>)>,
}

/// A decimal from `min` to `max`.
fn ranged(token: Token, min: f64, max: f64, what: &str) -> Parsed<f64> {
    // In `f64` from the text, so that `0.01` is not below 0.01.
    let value = decimal(token.text).and_then(|_| token.text.parse::<f64>().ok());
    match value {
        Some(v) if (min..=max).contains(&v) => Ok(v),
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

/// `LOW..HIGH`, each from `min` to `max`, `LOW` at most `HIGH`.
fn range(token: Token, min: f64, max: f64, what: &str) -> Parsed<(f64, f64)> {
    let (low, high) = token.text.split_once("..").ok_or_else(|| {
        token.error(
            ErrorCode::Syntax,
            format!("Expected a range such as `0.5..3`, not `{}`", token.text),
        )
    })?;
    let low = ranged(
        Token {
            text: low,
            pos: token.pos,
        },
        min,
        max,
        what,
    )?;
    let at = low_len(token.text) + 2;
    let high = ranged(
        Token {
            text: high,
            pos: token.at(at),
        },
        min,
        max,
        what,
    )?;
    if low > high {
        return Err(token.error(
            ErrorCode::InvalidArgument,
            format!("A range runs from low to high, not `{}`", token.text),
        ));
    }
    Ok((low, high))
}

fn low_len(text: &str) -> usize {
    text.split_once("..").map_or(0, |(l, _)| l.chars().count())
}

/// The value of a `key=value` or `key<value` word, as its own token.
fn value<'a>(t: Token<'a>, key: &str) -> Token<'a> {
    Token {
        text: &t.text[key.len() + 1..],
        pos: t.at(key.chars().count() + 1),
    }
}

fn place_line<'a>(node: &Node<'a>) -> Parsed<PlaceDef<'a>> {
    let tokens = &node.line.tokens;
    let keyword = tokens[0];
    let model = *tokens
        .get(1)
        .ok_or_else(|| keyword.end_error("Expected the name of the model to place".to_owned()))?;
    check_name(model)?;
    if let Some(extra) = tokens.get(super::MAX_OPTIONS + 2) {
        return Err(extra.error(
            ErrorCode::Syntax,
            format!("More than {} options", super::MAX_OPTIONS),
        ));
    }
    let mut place = PlaceDef {
        keyword,
        model,
        variants: None,
        spacing: 0.0,
        density: 0.0,
        slope: None,
        height: None,
        avoid: Vec::new(),
        near: None,
        rotate: false,
        scale: None,
        mask: None,
    };
    let (mut spacing, mut density) = (false, false);
    let mut seen: Vec<&str> = Vec::new();
    for &t in &tokens[2..] {
        let Some(at) = t.text.find(['=', '<']).filter(|&i| i > 0) else {
            return Err(t.error(
                ErrorCode::Syntax,
                format!("Expected `key=value` or `slope<D`, not `{}`", t.text),
            ));
        };
        let key = &t.text[..at];
        if seen.contains(&key) {
            return Err(t.error(ErrorCode::Syntax, format!("Option `{key}` is given twice")));
        }
        seen.push(key);
        let less = t.text[at..].starts_with('<');
        if less != (key == "slope") {
            return Err(t.error(
                ErrorCode::Syntax,
                if less {
                    format!("Only `slope` takes `<`, not `{key}`")
                } else {
                    "A slope is written `slope<D`, D the steepest in degrees".to_owned()
                },
            ));
        }
        let v = value(t, key);
        match key {
            "variants" => {
                let n = super::tree::whole(
                    v,
                    1,
                    u64::from(crate::document::MAX_VARIANTS),
                    "A number of variants",
                )?;
                place.variants = Some((n as u32, v));
            }
            "spacing" => {
                place.spacing = ranged(v, 0.01, MAX_METERS, "A spacing in meters")?;
                spacing = true;
            }
            "density" => {
                place.density = ranged(v, 0.0, 1000.0, "A density per square meter")?;
                density = true;
            }
            "slope" => {
                let degrees = super::tree::whole(v, 0, 90, "A slope in degrees")? as u32;
                let cos = crate::primitive::turn64(degrees, 360)[0];
                place.slope = Some(cos * cos);
            }
            "height" => {
                place.height = Some(range(v, -MAX_METERS, MAX_METERS, "A height in meters")?);
            }
            "scale" => place.scale = Some(range(v, 0.01, 100.0, "A scale")?),
            "rotate" => {
                if v.text != "random" {
                    return Err(v.error(
                        ErrorCode::InvalidArgument,
                        format!("`rotate=` takes `random`, not `{}`", v.text),
                    ));
                }
                place.rotate = true;
            }
            "avoid" => {
                let mut offset = 0;
                for part in v.text.split(',') {
                    let k = Token {
                        text: part,
                        pos: v.at(offset),
                    };
                    place.avoid.push((super::palette_key(k)?, k));
                    offset += part.chars().count() + 1;
                }
            }
            "near" => {
                let (name, distance) = v.text.split_once(':').ok_or_else(|| {
                    v.error(
                        ErrorCode::Syntax,
                        format!(
                            "Expected `near=MODEL:DISTANCE`, such as `near=oak:4`, not `{}`",
                            v.text
                        ),
                    )
                })?;
                let name = Token {
                    text: name,
                    pos: v.pos,
                };
                check_name(name)?;
                let distance = Token {
                    text: distance,
                    pos: v.at(name.text.chars().count() + 1),
                };
                place.near = Some((
                    name,
                    ranged(distance, 0.01, MAX_METERS, "A distance in meters")?,
                ));
            }
            _ => {
                return Err(t.error(
                    ErrorCode::Syntax,
                    format!(
                        "Unknown option `{key}` for `place`; expected `variants=`, `spacing=`, `density=`, `slope<`, `height=`, `avoid=`, `near=`, `rotate=` or `scale=`"
                    ),
                ));
            }
        }
    }
    let last = tokens[tokens.len() - 1];
    if !spacing {
        return Err(last.end_error(
            "Expected `spacing=`: the least distance between instances, in meters".to_owned(),
        ));
    }
    if !density {
        return Err(last.end_error("Expected `density=`: darts thrown per square meter".to_owned()));
    }
    for child in &node.children {
        let first = child.line.first();
        if first.text != "mask" {
            return Err(first.error(
                ErrorCode::Syntax,
                format!("Unexpected `{}` under `place`; expected `mask`", first.text),
            ));
        }
        if place.mask.is_some() {
            return Err(first.error(ErrorCode::Syntax, "`mask` is given twice"));
        }
        if let Some(extra) = child.line.tokens.get(1) {
            return Err(extra.error(
                ErrorCode::Syntax,
                format!("Unexpected `{}` after `mask`", extra.text),
            ));
        }
        let mut rows = Vec::new();
        for row in &child.children {
            no_children(row, "a row of a mask")?;
            if let Some(extra) = row.line.tokens.get(1) {
                return Err(extra.error(
                    ErrorCode::Syntax,
                    "A row of a mask is one word, without spaces",
                ));
            }
            let token = row.line.first();
            if let Some((i, c)) = token
                .text
                .chars()
                .enumerate()
                .find(|&(_, c)| c != '#' && c != '.')
            {
                return Err(Error::at(
                    token.at(i),
                    ErrorCode::Syntax,
                    format!("A mask has `#` for open cells and `.` for closed ones, not `{c}`"),
                ));
            }
            rows.push(token);
        }
        place.mask = Some((first, rows));
    }
    Ok(place)
}

impl<'a> Parser<'a, '_> {
    /// `scatter NAME on=TERRAIN [seed=0] [instancing=gpu|nodes]` with `place` lines.
    pub(super) fn scatter(&mut self, node: &Node<'a>) -> Parsed<()> {
        let mut header = Header::new(node, "scatter")?;
        let name = header.name;
        if let Some(extra) = header.args.first() {
            return Err(extra.error(
                ErrorCode::Syntax,
                format!("Unexpected `{}` after the scatter's name", extra.text),
            ));
        }
        let last = node.line.tokens[node.line.tokens.len() - 1];
        let on = header.option("on").ok_or_else(|| {
            last.end_error("Expected `on=TERRAIN`: the terrain to scatter over".to_owned())
        })?;
        check_name(on)?;
        let seed = header
            .option("seed")
            .map(|t| super::tree::whole(t, 0, u64::MAX, "A seed"))
            .transpose()?
            .unwrap_or(0);
        let instancing = match header.option("instancing") {
            None => Instancing::Gpu,
            Some(t) => match t.text {
                "gpu" => Instancing::Gpu,
                "nodes" => Instancing::Nodes,
                _ => {
                    return Err(t.error(
                        ErrorCode::InvalidArgument,
                        format!("`instancing=` is `gpu` or `nodes`, not `{}`", t.text),
                    ));
                }
            },
        };
        header.finish("scatter", "`on=`, `seed=` or `instancing=`")?;
        let mut places = Vec::new();
        for child in &node.children {
            let first = child.line.first();
            if first.text != "place" {
                self.errors.push(first.error(
                    ErrorCode::Syntax,
                    format!("Unexpected `{}` in a scatter; expected `place`", first.text),
                ));
                continue;
            }
            if places.len() == MAX_PLACES {
                self.errors.push(first.error(
                    ErrorCode::LimitExceeded,
                    format!("A scatter has at most {MAX_PLACES} `place` lines"),
                ));
                break;
            }
            match place_line(child) {
                Ok(p) => places.push(p),
                Err(e) => self.errors.push(e),
            }
        }
        if places.is_empty() && node.children.is_empty() {
            return Err(name.error(
                ErrorCode::Syntax,
                "A scatter needs `place` lines, indented under it",
            ));
        }
        self.scatters.push(ScatterDef {
            name,
            on,
            seed,
            instancing,
            places,
        });
        Ok(())
    }

    /// Places the scatters on the document's terrains. A name that a definition with
    /// errors had is passed over without a second error.
    pub(super) fn resolve_scatters(&mut self, document: &Document) -> Vec<Scatter> {
        let mut out = Vec::new();
        let mut first: HashMap<&str, crate::Position> = HashMap::new();
        let defined: Vec<&str> = self.order.iter().map(|&d| self.def_name(d).text).collect();
        let defs = std::mem::take(&mut self.scatters);
        let mut budget = Budget {
            darts: MAX_DARTS,
            instances: MAX_INSTANCES,
            tests: MAX_TESTS,
        };
        'scatters: for def in &defs {
            if let Some(&at) = first.get(def.name.text) {
                self.errors
                    .push(duplicate(def.name, "Scatter", at, self.names));
                continue;
            }
            first.insert(def.name.text, def.name.pos);
            let Some(terrain) = document.terrain(def.on.text) else {
                if !defined.contains(&def.on.text) {
                    self.errors.push(def.on.error(
                        ErrorCode::UnknownName,
                        format!("Unknown terrain `{}`", def.on.text),
                    ));
                } else if document.model(def.on.text).is_some()
                    || document.shape_model(def.on.text).is_some()
                {
                    self.errors.push(def.on.error(
                        ErrorCode::InvalidArgument,
                        format!("`{}` is a model, not a terrain", def.on.text),
                    ));
                }
                continue;
            };
            let [w, d] = terrain.size();
            let mut places = Vec::new();
            for (i, p) in def.places.iter().enumerate() {
                let name = p.model.text;
                let model = document.model(name).is_some() || document.shape_model(name).is_some();
                if !model {
                    if document.terrain(name).is_some() {
                        self.errors.push(p.model.error(
                            ErrorCode::InvalidArgument,
                            format!("`{name}` is a terrain; a scatter places models"),
                        ));
                    } else if !defined.contains(&name) {
                        self.errors.push(
                            p.model
                                .error(ErrorCode::UnknownName, format!("Unknown model `{name}`")),
                        );
                    }
                    continue 'scatters;
                }
                let variants = p.variants.map_or(1, |(n, _)| n);
                let seed = match (p.variants, document.generator(name)) {
                    (Some((n, _)), Some(g)) if n > 1 => Some(g.seed()),
                    (Some((n, t)), None) if n > 1 => {
                        self.errors.push(t.error(
                            ErrorCode::InvalidArgument,
                            format!("`{name}` is not a tree, bush or rock, so it has no variants"),
                        ));
                        continue 'scatters;
                    }
                    _ => None,
                };
                for &(k, t) in &p.avoid {
                    if !terrain.keys.iter().any(|&(c, _)| c == k) {
                        self.errors.push(t.error(
                            ErrorCode::UnknownName,
                            format!(
                                "Key `{k}` is not in the palette of terrain `{}`",
                                def.on.text
                            ),
                        ));
                        continue 'scatters;
                    }
                }
                let near = match p.near {
                    Some((target, r)) => {
                        let lines: Vec<usize> = def.places[..i]
                            .iter()
                            .enumerate()
                            .filter(|(_, q)| q.model.text == target.text)
                            .map(|(j, _)| j)
                            .collect();
                        if lines.is_empty() {
                            self.errors.push(target.error(
                                ErrorCode::UnknownName,
                                format!(
                                    "`near=` names a model placed by an earlier line of the scatter, not `{}`",
                                    target.text
                                ),
                            ));
                            continue 'scatters;
                        }
                        Some((lines, r))
                    }
                    None => None,
                };
                let mask = match &p.mask {
                    Some((keyword, rows)) => match mask(keyword, rows, w, d) {
                        Ok(m) => Some(m),
                        Err(e) => {
                            self.errors.push(e);
                            continue 'scatters;
                        }
                    },
                    None => None,
                };
                places.push(Place {
                    model: name.to_owned(),
                    seed,
                    variants,
                    spacing: p.spacing,
                    density: p.density,
                    slope: p.slope,
                    height: p.height,
                    avoid: p.avoid.iter().map(|&(k, _)| k).collect(),
                    mask,
                    near,
                    rotate: p.rotate,
                    scale: p.scale,
                });
            }
            let placed = scatter::scatter(
                def.name.text,
                terrain,
                def.instancing,
                def.seed,
                &places,
                &mut budget,
            );
            match placed {
                Ok(s) => out.push(s),
                Err(TooMany::Darts(i)) => self.errors.push(def.places[i].keyword.error(
                    ErrorCode::LimitExceeded,
                    format!(
                        "A document's scatters throw at most {MAX_DARTS} darts (density times the terrain's area, line by line); this line of scatter `{}` goes over",
                        def.name.text
                    ),
                )),
                Err(TooMany::Tests(i)) => self.errors.push(def.places[i].keyword.error(
                    ErrorCode::LimitExceeded,
                    format!(
                        "A document's scatters make at most {MAX_TESTS} distance tests (a dart against the instances near it); this line of scatter `{}` goes over: fewer darts, or a larger spacing on earlier lines",
                        def.name.text
                    ),
                )),
                Err(TooMany::Instances(i)) => self.errors.push(def.places[i].keyword.error(
                    ErrorCode::LimitExceeded,
                    format!(
                        "A document's scatters place at most {MAX_INSTANCES} instances; this line of scatter `{}` goes over",
                        def.name.text
                    ),
                )),
            }
        }
        out
    }
}

/// A mask's rows, `depth` rows of `width` cells, as open cells.
fn mask(keyword: &Token, rows: &[Token], width: u32, depth: u32) -> Parsed<Vec<bool>> {
    if rows.len() != depth as usize {
        return Err(keyword.error(
            ErrorCode::SizeMismatch,
            format!("`mask` has {} rows; the terrain has {depth}", rows.len()),
        ));
    }
    let mut open = Vec::with_capacity((width * depth) as usize);
    for row in rows {
        let n = row.text.chars().count();
        if n != width as usize {
            return Err(row.error(
                ErrorCode::SizeMismatch,
                format!("A row of the mask has {n} cells; the terrain has {width}"),
            ));
        }
        open.extend(row.text.chars().map(|c| c == '#'));
    }
    Ok(open)
}
