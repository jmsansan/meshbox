//! `terrain NAME WxD palette=P` (#24): a heightmap written as a grid of heights at
//! the cells' corners, painted with a grid of keys, one per cell.

use std::collections::{HashMap, HashSet};

use super::lex::{Node, Token};
use super::{
    Header, MAX_EXACT_SIDE, MAX_UNIT, MIN_UNIT, Parsed, Parser, check_name, first_error, length,
    palette_key, size,
};
use crate::noise::{MAX_OCTAVES, Noise};
use crate::palette::Palette;
use crate::terrain::{Edit, Terrain, TerrainStyle, apply};
use crate::terrain_paint::{Compare, Paint, Path, Rule, paint};
use crate::{Error, ErrorCode, Position};

/// A terrain as written, before its keys are looked up in its palette.
pub(crate) struct TerrainDef<'a> {
    pub name: Token<'a>,
    /// `[width, depth]` in cells.
    pub size: [u32; 2],
    pub palette: Token<'a>,
    pub cell: f32,
    pub step: f32,
    pub style: TerrainStyle,
    pub skirt: Option<f32>,
    /// `chunk=`: the side of its glb chunks in cells.
    pub chunk: Option<u32>,
    /// `key=`: the key of the cells that no `paint` row covers.
    pub key: Option<(char, Token<'a>)>,
    /// The `heights` grid and the edits, in the order written.
    pub edits: Vec<Step<'a>>,
    /// The `paint` rows, from the back, each with its index.
    pub paint: Option<Vec<(usize, Token<'a>)>>,
    /// Whether its blocks had no error: only then is the terrain made.
    /// The rules and paths, in the order written.
    pub paints: Vec<PaintDef<'a>>,
    /// `water level= key=`.
    pub water: Option<(f32, (char, Token<'a>))>,
    /// `borders dither=`: 2 or 4, or 0.
    pub dither: u32,
    pub body_ok: bool,
}

/// A step that makes a terrain's heights: the `heights` grid, added where it is
/// written, or an edit.
pub(crate) enum Step<'a> {
    /// The rows of the grid, from the back, each with its index.
    Grid(Vec<(usize, Token<'a>)>),
    Edit(Edit),
}

/// The value of a height character: `0` to `9`, then `a` to `z` for 10 to 35.
fn height_value(c: char) -> Option<u32> {
    match c {
        '0'..='9' => Some(c as u32 - '0' as u32),
        'a'..='z' => Some(c as u32 - 'a' as u32 + 10),
        _ => None,
    }
}

/// A length option within the bounds of a unit, in meters.
fn meters(token: Token, what: &str) -> Parsed<f32> {
    let v = length(token)?;
    if !(MIN_UNIT..=MAX_UNIT).contains(&v) {
        return Err(token.error(
            ErrorCode::InvalidArgument,
            format!(
                "{what} is 1/65536 to {MAX_UNIT} meters, not `{}`",
                token.text
            ),
        ));
    }
    Ok(v)
}

impl<'a> Parser<'a, '_> {
    /// `terrain NAME WxD palette=P [cell=] [step=] [style=] [skirt=] [chunk=] [key=]` with
    /// `heights` and `paint` blocks.
    pub(super) fn terrain(&mut self, node: &Node<'a>) -> Parsed<()> {
        let mut header = Header::new(node, "terrain")?;
        let name = header.name;
        let size_token = *header.args.first().ok_or_else(|| {
            name.end_error(
                "Expected the terrain's size in cells after its name, such as `16x16`".to_owned(),
            )
        })?;
        if let Some(extra) = header.args.get(1) {
            return Err(extra.error(
                ErrorCode::Syntax,
                format!("Unexpected `{}` after the terrain's size", extra.text),
            ));
        }
        let [width, depth]: [u32; 2] = size(
            size_token,
            self.limits.max_terrain_side.min(MAX_EXACT_SIDE),
            "16x16",
        )?;
        // A terrain's corners count toward `max_terrain_vertices` once the terrain is
        // made; one terrain alone must fit.
        let corners = (u64::from(width) + 1) * (u64::from(depth) + 1);
        let cells = u64::from(width) * u64::from(depth);
        let fits = usize::try_from(corners)
            .ok()
            .and_then(|c| c.checked_mul(8))
            .is_some_and(|bytes| bytes <= isize::MAX as usize);
        if !fits || corners > self.limits.max_terrain_vertices {
            return Err(size_token.error(
                ErrorCode::LimitExceeded,
                format!(
                    "With terrain `{}`, the terrains have more corners than the limit of {}",
                    name.text, self.limits.max_terrain_vertices
                ),
            ));
        }
        let palette = header.option("palette").ok_or_else(|| {
            node.line.tokens[node.line.tokens.len() - 1]
                .end_error("Expected `palette=NAME`: the palette of the terrain's keys".to_owned())
        });
        let palette = palette.and_then(|p| check_name(p).map(|_| p));
        let cell = header
            .option("cell")
            .map(|t| meters(t, "A cell's side"))
            .transpose();
        let step = header
            .option("step")
            .map(|t| meters(t, "A height step"))
            .transpose();
        let skirt = header
            .option("skirt")
            .map(|t| meters(t, "A skirt's depth"))
            .transpose();
        let chunk = header
            .option("chunk")
            .map(|t| chunk_side(t, [width, depth]))
            .transpose();
        let style = header
            .option("style")
            .map(|t| match t.text {
                "smooth" => Ok(TerrainStyle::Smooth),
                "flat" => Ok(TerrainStyle::Flat),
                "terraced" => Ok(TerrainStyle::Terraced),
                other => Err(t.error(
                    ErrorCode::InvalidArgument,
                    format!(
                        "Unknown terrain style `{other}`; expected `smooth`, `flat` or `terraced`"
                    ),
                )),
            })
            .transpose();
        let key = header
            .option("key")
            .map(|t| palette_key(t).map(|k| (k, t)))
            .transpose();
        let rest = header.finish(
            "terrain",
            "`palette=`, `cell=`, `step=`, `style=`, `skirt=`, `chunk=` or `key=`",
        );
        first_error([
            palette.as_ref().err(),
            cell.as_ref().err(),
            step.as_ref().err(),
            skirt.as_ref().err(),
            chunk.as_ref().err(),
            style.as_ref().err(),
            key.as_ref().err(),
            rest.as_ref().err(),
        ])?;
        let (Ok(palette), Ok(cell), Ok(step), Ok(skirt), Ok(chunk), Ok(style), Ok(key)) =
            (palette, cell, step, skirt, chunk, style, key)
        else {
            return Err(name.error(ErrorCode::Syntax, "Malformed terrain header"));
        };
        let found = self.errors.found();
        let mut heights: Option<Position> = None;
        let mut paint: Option<(Vec<(usize, Token<'a>)>, Position)> = None;
        let mut edits = Vec::new();
        let mut paints: Vec<PaintDef<'a>> = Vec::new();
        let mut water: Option<(f32, (char, Token<'a>), Position)> = None;
        let mut dither: Option<(u32, Position)> = None;
        for child in &node.children {
            let first = child.line.first();
            match first.text {
                "heights" | "paint" => {}
                "noise" | "raise" | "lower" | "flatten" | "set" => {
                    match edit(child, [width, depth]) {
                        Ok(e) => {
                            // Each edit walks every corner, each octave of noise once:
                            // bounded for the whole document.
                            let passes = match e {
                                Edit::Noise { noise, .. } => u64::from(noise.octaves),
                                _ => 1,
                            };
                            let max = self
                                .limits
                                .max_terrain_vertices
                                .saturating_mul(MAX_EDIT_WORK);
                            self.terrain_work = self
                                .terrain_work
                                .saturating_add(corners.saturating_mul(passes));
                            if self.terrain_work > max {
                                self.errors.push(first.error(
                                    ErrorCode::LimitExceeded,
                                    format!(
                                        "Terrain edits and painting walk more corners and cells than the limit of {max} ({MAX_EDIT_WORK} times `max_terrain_vertices`)"
                                    ),
                                ));
                            } else {
                                edits.push(Step::Edit(e));
                            }
                        }
                        Err(e) => self.errors.push(e),
                    }
                    continue;
                }
                "rule" | "path" => {
                    match paint_line(child) {
                        Ok(p) => {
                            // A rule walks every cell once, a path once a segment.
                            let passes = match &p {
                                PaintDef::Path { points, .. } => points.len().max(2) as u64 - 1,
                                PaintDef::Rule { .. } => 1,
                            };
                            let max = self
                                .limits
                                .max_terrain_vertices
                                .saturating_mul(MAX_EDIT_WORK);
                            self.terrain_work = self
                                .terrain_work
                                .saturating_add(cells.saturating_mul(passes));
                            if self.terrain_work > max {
                                self.errors.push(first.error(
                                    ErrorCode::LimitExceeded,
                                    format!(
                                        "Terrain edits and painting walk more corners and cells than the limit of {max} ({MAX_EDIT_WORK} times `max_terrain_vertices`)"
                                    ),
                                ));
                            } else {
                                paints.push(p);
                            }
                        }
                        Err(e) => self.errors.push(e),
                    }
                    continue;
                }
                "water" | "borders" => {
                    let once = if first.text == "water" {
                        water.as_ref().map(|(_, _, at)| *at)
                    } else {
                        dither.map(|(_, at)| at)
                    };
                    if let Some(at) = once {
                        self.errors.push(first.error(
                            ErrorCode::DuplicateName,
                            format!("`{}` is already written on line {}", first.text, at.line),
                        ));
                        continue;
                    }
                    let parsed = if first.text == "water" {
                        water_line(child).map(|(level, key)| water = Some((level, key, first.pos)))
                    } else {
                        borders_line(child).map(|n| dither = Some((n, first.pos)))
                    };
                    if let Err(e) = parsed {
                        self.errors.push(e);
                    }
                    continue;
                }
                other => {
                    self.errors.push(first.error(
                        ErrorCode::Syntax,
                        format!(
                            "Unexpected `{other}` in a terrain; expected `heights`, `paint`, `noise`, `raise`, `lower`, `flatten`, `set`, `rule`, `path`, `water` or `borders`"
                        ),
                    ));
                    continue;
                }
            }
            if let Some(extra) = child.line.tokens.get(1) {
                self.errors.push(extra.error(
                    ErrorCode::Syntax,
                    format!("Unexpected `{}` after `{}`", extra.text, first.text),
                ));
                continue;
            }
            let before = if first.text == "heights" {
                heights.replace(first.pos)
            } else {
                paint.as_ref().map(|(_, at)| *at)
            };
            if let Some(at) = before {
                if first.text == "heights" {
                    heights = Some(at);
                }
                self.errors.push(first.error(
                    ErrorCode::DuplicateName,
                    format!("`{}` is already written on line {}", first.text, at.line),
                ));
                continue;
            }
            if first.text == "heights" {
                let rows = rows(
                    &mut self.errors,
                    child,
                    width + 1,
                    depth + 1,
                    "corner heights",
                );
                // Height characters are checked here: they need no palette.
                for &(_, row) in &rows {
                    for (x, c) in row.text.chars().enumerate() {
                        if height_value(c).is_none() && self.errors.keeps(Some(row.at(x))) {
                            self.errors.push(Error::at(
                                row.at(x),
                                ErrorCode::InvalidArgument,
                                format!("Height `{c}` is not `0` to `9` or `a` to `z` (10 to 35)"),
                            ));
                        }
                    }
                }
                edits.push(Step::Grid(rows));
            } else {
                let rows = rows(&mut self.errors, child, width, depth, "cell keys");
                paint = Some((rows, first.pos));
            }
        }
        if paint.is_none() && key.is_none() {
            self.errors.push(name.error(
                ErrorCode::Syntax,
                format!(
                    "Terrain `{}` needs a `paint` grid or `key=`: the key of its cells",
                    name.text
                ),
            ));
        }
        self.terrains.push(TerrainDef {
            name,
            size: [width, depth],
            palette,
            cell: cell.unwrap_or(1.0),
            step: step.unwrap_or(0.25),
            style: style.unwrap_or(TerrainStyle::Smooth),
            skirt,
            chunk,
            key,
            edits,
            paints,
            water: water.map(|(level, key, _)| (level, key)),
            dither: dither.map_or(0, |(n, _)| n),
            paint: paint.map(|(r, _)| r),
            body_ok: self.errors.found() == found,
        });
        self.order
            .push(super::Def::Terrain(self.terrains.len() - 1));
        Ok(())
    }

    /// The terrains, `None` for those with errors, which are reported; `skip` holds
    /// the definitions whose names were taken already.
    pub(super) fn resolve_terrains(
        &mut self,
        index: &HashMap<&str, usize>,
        palettes: &[Palette],
        written: &HashSet<&str>,
        skip: &dyn Fn(usize) -> bool,
    ) -> Vec<Option<Terrain>> {
        let mut out = Vec::with_capacity(self.terrains.len());
        for (i, def) in self.terrains.iter().enumerate() {
            if skip(i) {
                out.push(None);
                continue;
            }
            let Some(&p) = index.get(def.palette.text) else {
                if !written.contains(def.palette.text) {
                    self.errors.push(def.palette.error(
                        ErrorCode::UnknownName,
                        format!("Unknown palette `{}`", def.palette.text),
                    ));
                }
                out.push(None);
                continue;
            };
            let palette = &palettes[p];
            if palette.keys.len() > u16::MAX as usize {
                self.errors.push(def.palette.error(
                    ErrorCode::LimitExceeded,
                    format!(
                        "Palette `{}` has more than {} keys, the most a terrain can use",
                        palette.name,
                        u16::MAX
                    ),
                ));
                out.push(None);
                continue;
            }
            let [w, d] = def.size.map(|s| s as usize);
            let mut ok = def.body_ok;
            // A cell's key must be visible: a terrain has no holes.
            let slot = |key: char, at: Position, errors: &mut crate::error::Errors| match palette
                .keys
                .iter()
                .position(|&(k, _)| k == key)
            {
                Some(k) if palette.keys[k].1.a > 0 && key != '.' => Some(k as u16),
                found => {
                    if errors.keeps(Some(at)) {
                        errors.push(match found {
                            None if key != '.' => Error::at(
                                at,
                                ErrorCode::UnknownName,
                                format!("Key `{key}` is not in palette `{}`", palette.name),
                            ),
                            _ => Error::at(
                                at,
                                ErrorCode::InvalidArgument,
                                format!(
                                    "A terrain's cell needs a visible key, not the empty `{key}`"
                                ),
                            ),
                        });
                    }
                    None
                }
            };
            let fill = match def.key {
                Some((k, t)) => match slot(k, t.pos, &mut self.errors) {
                    Some(s) => Some(s),
                    None => {
                        ok = false;
                        None
                    }
                },
                None => None,
            };
            // The keys of rules, paths and water, found in the palette.
            let mut resolved: Vec<Paint> = Vec::with_capacity(def.paints.len());
            for p in &def.paints {
                let (PaintDef::Rule { key, .. } | PaintDef::Path { key, .. }) = p;
                let Some(k) = slot(key.0, key.1.pos, &mut self.errors) else {
                    ok = false;
                    continue;
                };
                resolved.push(match p {
                    PaintDef::Rule { slope, height, .. } => Paint::Rule(Rule {
                        key: k,
                        slope: *slope,
                        height: *height,
                    }),
                    PaintDef::Path { width, points, .. } => Paint::Path(Path {
                        key: k,
                        width: *width,
                        points: points.clone(),
                    }),
                });
            }
            let water = match def.water {
                Some((level, (k, t))) => match slot(k, t.pos, &mut self.errors) {
                    Some(s) => Some((level, s)),
                    None => {
                        ok = false;
                        None
                    }
                },
                None => None,
            };
            // Keys are checked before anything is allocated.
            if let Some(rows) = &def.paint {
                for &(_, row) in rows {
                    for (x, key) in row.text.chars().enumerate() {
                        if slot(key, row.at(x), &mut self.errors).is_none() {
                            ok = false;
                        }
                    }
                }
            }
            if !ok {
                out.push(None);
                continue;
            }
            let corners = (w as u64 + 1) * (d as u64 + 1);
            let total = self.terrain_corners.saturating_add(corners);
            if total > self.limits.max_terrain_vertices {
                // As for voxel models: not told again past an earlier error.
                if self.errors.found() == 0 {
                    self.errors.push(def.name.error(
                        ErrorCode::LimitExceeded,
                        format!(
                            "With terrain `{}`, the terrains have more corners than the limit of {}",
                            def.name.text, self.limits.max_terrain_vertices
                        ),
                    ));
                }
                out.push(None);
                continue;
            }
            self.terrain_corners = total;
            let mut cells = vec![fill.unwrap_or(0); w * d];
            if let Some(rows) = &def.paint {
                for &(z, row) in rows.iter().filter(|(z, _)| *z < d) {
                    for (x, key) in row.text.chars().take(w).enumerate() {
                        if let Some(k) = palette.keys.iter().position(|&(k, _)| k == key) {
                            cells[z * w + x] = k as u16;
                        }
                    }
                }
            }
            let mut heights = vec![0.0f32; (w + 1) * (d + 1)];
            for step in &def.edits {
                match step {
                    // The grid adds to the heights made before it.
                    Step::Grid(rows) => {
                        for &(z, row) in rows.iter().filter(|(z, _)| *z <= d) {
                            for (x, c) in row.text.chars().take(w + 1).enumerate() {
                                if let Some(v) = height_value(c) {
                                    heights[z * (w + 1) + x] += v as f32 * def.step;
                                }
                            }
                        }
                    }
                    Step::Edit(e) => apply(e, &mut heights, def.size),
                }
            }
            if !heights.iter().all(|h| h.is_finite()) {
                self.errors.push(def.name.error(
                    ErrorCode::LimitExceeded,
                    format!(
                        "Terrain `{}` has heights past what `f32` holds",
                        def.name.text
                    ),
                ));
                out.push(None);
                continue;
            }
            let mut terrain = Terrain {
                name: def.name.text.to_owned(),
                size: def.size,
                palette: p,
                cell: def.cell,
                style: def.style,
                skirt: def.skirt,
                chunk: def.chunk,
                heights,
                cells,
                keys: palette.keys.clone(),
                water,
                dither: def.dither,
            };
            paint(&mut terrain, &resolved);
            out.push(Some(terrain));
        }
        out
    }
}

/// The rows of a terrain's block: `depth` rows of `width` characters, each with its
/// index from the back. Errors go to `errors`; rows of the wrong width are returned
/// too, so that their characters are still checked.
fn rows<'a>(
    errors: &mut crate::error::Errors,
    node: &Node<'a>,
    width: u32,
    depth: u32,
    what: &str,
) -> Vec<(usize, Token<'a>)> {
    let mut out = Vec::new();
    for child in &node.children {
        let tokens = &child.line.tokens;
        let row = tokens[0];
        if out.len() == depth as usize {
            errors.push(row.error(
                ErrorCode::SizeMismatch,
                format!("More than {depth} rows of {what}; the terrain needs {depth}"),
            ));
            break;
        }
        if let Some(extra) = tokens.get(1) {
            errors.push(extra.error(
                ErrorCode::Syntax,
                format!("A row of {what} is one word, without spaces"),
            ));
            continue;
        }
        if let Err(e) = super::no_children(child, "a row of a terrain") {
            errors.push(e);
        }
        let length = row.text.chars().count();
        if length != width as usize {
            let at = if length > width as usize {
                row.at(width as usize)
            } else {
                row.end()
            };
            errors.push(Error::at(
                at,
                ErrorCode::SizeMismatch,
                format!("A row has {length} {what}; the terrain needs {width}"),
            ));
        }
        out.push((out.len(), row));
    }
    if out.len() < depth as usize {
        errors.push(node.line.first().error(
            ErrorCode::SizeMismatch,
            format!(
                "`{}` has {} rows; the terrain needs {depth}",
                node.line.first().text,
                out.len()
            ),
        ));
    }
    out
}

/// How many times `max_terrain_vertices` terrain edits may walk corners in one document, each
/// octave of noise counted: enough for dozens of edits of every corner.
pub(crate) const MAX_EDIT_WORK: u64 = 16;

/// The largest coordinate, radius or height an edit takes.
const MAX_EDIT: f32 = 65536.0;

/// A decimal within ±[`MAX_EDIT`].
fn bounded(token: Token, what: &str) -> Parsed<f32> {
    let v = super::decimal(token.text).ok_or_else(|| {
        token.error(
            ErrorCode::Syntax,
            format!(
                "Expected {what}, a decimal such as `2.5`, not `{}`",
                token.text
            ),
        )
    })?;
    if v.abs() > MAX_EDIT {
        return Err(token.error(
            ErrorCode::InvalidArgument,
            format!("{what} is within {MAX_EDIT}, not `{}`", token.text),
        ));
    }
    Ok(v)
}

/// Two decimals `x,z` within ±[`MAX_EDIT`], or their tokens' error.
fn pair(token: Token) -> Parsed<[f32; 2]> {
    let invalid = || {
        token.error(
            ErrorCode::Syntax,
            format!(
                "Expected a corner `x,z` such as `20,30`, not `{}`",
                token.text
            ),
        )
    };
    let (x, z) = token.text.split_once(',').ok_or_else(invalid)?;
    let x = super::decimal(x).ok_or_else(invalid)?;
    let z = super::decimal(z).ok_or_else(invalid)?;
    if x.abs() > MAX_EDIT || z.abs() > MAX_EDIT {
        return Err(token.error(
            ErrorCode::InvalidArgument,
            format!("A corner is within {MAX_EDIT} cells, not `{}`", token.text),
        ));
    }
    Ok([x, z])
}

/// A whole number from `min` to `max`.
fn whole(token: Token, min: u64, max: u64, what: &str) -> Parsed<u64> {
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

/// An edit line of a terrain `size` cells wide and deep: `noise`, `raise`, `lower`,
/// `flatten` or `set`, with its options.
fn edit(node: &Node, size: [u32; 2]) -> Parsed<Edit> {
    let tokens = &node.line.tokens;
    let what = tokens[0].text;
    super::no_children(node, "an edit of a terrain")?;
    // Few, so that checking for duplicates stays cheap.
    if let Some(extra) = tokens.get(super::MAX_OPTIONS + 1) {
        return Err(extra.error(
            ErrorCode::Syntax,
            format!("More than {} options", super::MAX_OPTIONS),
        ));
    }
    let mut options: Vec<(Token, Token)> = Vec::new();
    for &token in &tokens[1..] {
        let Some((key, value)) = token.text.split_once('=').filter(|(k, _)| !k.is_empty()) else {
            return Err(token.error(
                ErrorCode::Syntax,
                format!(
                    "Expected an option such as `radius=4`, not `{}`",
                    token.text
                ),
            ));
        };
        if options.iter().any(|(k, _)| k.text == key) {
            return Err(token.error(ErrorCode::Syntax, format!("Option `{key}` is given twice")));
        }
        options.push((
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
    let allowed: &[&str] = match what {
        "noise" => &["cell", "octaves", "roughness", "seed", "range"],
        "raise" | "lower" => &["at", "radius", "by"],
        "flatten" => &["at", "radius", "to"],
        _ => &["at", "to"],
    };
    if let Some((key, _)) = options.iter().find(|(k, _)| !allowed.contains(&k.text)) {
        let list: Vec<String> = allowed.iter().map(|a| format!("`{a}=`")).collect();
        return Err(key.error(
            ErrorCode::Syntax,
            format!(
                "Unknown option `{}` for `{what}`; expected {}",
                key.text,
                list.join(", ")
            ),
        ));
    }
    let get = |key: &str| options.iter().find(|(k, _)| k.text == key).map(|(_, v)| *v);
    let need = |key: &str| {
        get(key).ok_or_else(|| {
            tokens[tokens.len() - 1].end_error(format!("Expected `{key}=` for `{what}`"))
        })
    };
    let radius = |t: Token| -> Parsed<f32> {
        let r = bounded(t, "A radius")?;
        if r <= 0.0 {
            return Err(t.error(
                ErrorCode::InvalidArgument,
                format!("A radius is more than 0, not `{}`", t.text),
            ));
        }
        Ok(r)
    };
    match what {
        "noise" => {
            let cell = whole(need("cell")?, 1, 65536, "A noise cell")? as u32;
            let octaves = match get("octaves") {
                Some(t) => whole(t, 1, u64::from(MAX_OCTAVES), "Octaves")? as u32,
                None => 1,
            };
            let roughness = match get("roughness") {
                Some(t) => whole(t, 0, 100, "A roughness")? as u32,
                None => 50,
            };
            let seed = match get("seed") {
                Some(t) => whole(t, 0, u64::MAX, "A seed")?,
                None => 0,
            };
            let range = need("range")?;
            let invalid = || {
                range.error(
                    ErrorCode::Syntax,
                    format!(
                        "Expected a range of heights such as `0..4`, not `{}`",
                        range.text
                    ),
                )
            };
            let (lo, hi) = range.text.split_once("..").ok_or_else(invalid)?;
            let (low, high) = (
                super::decimal(lo).ok_or_else(invalid)?,
                super::decimal(hi).ok_or_else(invalid)?,
            );
            if low.abs() > MAX_EDIT || high.abs() > MAX_EDIT || low > high {
                return Err(range.error(
                    ErrorCode::InvalidArgument,
                    format!(
                        "A range is from a low to a high height within {MAX_EDIT} meters, not `{}`",
                        range.text
                    ),
                ));
            }
            Ok(Edit::Noise {
                noise: Noise {
                    cell,
                    octaves,
                    roughness,
                    seed,
                },
                low,
                high,
            })
        }
        "raise" | "lower" => {
            let at = pair(need("at")?)?;
            let r = radius(need("radius")?)?;
            let by_token = need("by")?;
            let by = bounded(by_token, "A height")?;
            if by < 0.0 {
                return Err(by_token.error(
                    ErrorCode::InvalidArgument,
                    format!(
                        "`by=` is how far to {what}, at least 0, not `{}`",
                        by_token.text
                    ),
                ));
            }
            let by = if what == "lower" { -by } else { by };
            Ok(Edit::Bump { at, radius: r, by })
        }
        "flatten" => Ok(Edit::Flatten {
            at: pair(need("at")?)?,
            radius: radius(need("radius")?)?,
            to: bounded(need("to")?, "A height")?,
        }),
        _ => {
            let at_token = need("at")?;
            // Whole numbers, read as such: a decimal never rounds onto a corner.
            let corner = at_token.text.split_once(',').and_then(|(x, z)| {
                let n = |s: &str| {
                    s.parse::<u32>()
                        .ok()
                        .filter(|_| s.bytes().all(|b| b.is_ascii_digit()))
                };
                Some([n(x)?, n(z)?])
            });
            let Some([x, z]) = corner.filter(|&[x, z]| x <= size[0] && z <= size[1]) else {
                return Err(at_token.error(
                    ErrorCode::InvalidArgument,
                    format!(
                        "`set` takes a corner of the grid in whole numbers, `0,0` to `{},{}`, not `{}`",
                        size[0], size[1], at_token.text
                    ),
                ));
            };
            Ok(Edit::Set {
                at: [x, z],
                to: bounded(need("to")?, "A height")?,
            })
        }
    }
}

/// A rule or a path as written, before its key is found in the palette.
pub(crate) enum PaintDef<'a> {
    Rule {
        key: (char, Token<'a>),
        slope: Option<(Compare, f64)>,
        height: Option<(Compare, f64)>,
    },
    Path {
        key: (char, Token<'a>),
        width: f32,
        points: Vec<[f32; 2]>,
    },
}

/// The most points of a path.
const MAX_POINTS: usize = 4096;

/// The `key=` of a painting line.
fn key_option(token: Token) -> Parsed<(char, Token)> {
    let value = Token {
        text: &token.text["key=".len()..],
        pos: token.at("key=".len()),
    };
    Ok((palette_key(value)?, value))
}

/// `rule key=K [slope>D|slope<D] [height>H|height<H]` or `path key=K [width=W]
/// points=X,Z X,Z ...`.
fn paint_line<'a>(node: &Node<'a>) -> Parsed<PaintDef<'a>> {
    let tokens = &node.line.tokens;
    let what = tokens[0].text;
    super::no_children(node, "a painting line")?;
    let mut key = None;
    let twice = |t: Token| {
        t.error(
            ErrorCode::Syntax,
            format!(
                "`{}` is given twice",
                t.text.split(['=', '>', '<']).next().unwrap_or("")
            ),
        )
    };
    if what == "rule" {
        let (mut slope, mut height) = (None, None);
        for &t in &tokens[1..] {
            if t.text.starts_with("key=") {
                if key.is_some() {
                    return Err(twice(t));
                }
                key = Some(key_option(t)?);
                continue;
            }
            let Some(at) = t.text.find(['>', '<']) else {
                return Err(t.error(
                    ErrorCode::Syntax,
                    format!(
                        "Expected `key=`, `slope>D`, `slope<D`, `height>H` or `height<H`, not `{}`",
                        t.text
                    ),
                ));
            };
            let (name, rest) = t.text.split_at(at);
            let compare = if rest.starts_with('>') {
                Compare::Above
            } else {
                Compare::Below
            };
            let value = Token {
                text: &rest[1..],
                pos: t.at(name.chars().count() + 1),
            };
            match name {
                "slope" => {
                    if slope.is_some() {
                        return Err(twice(t));
                    }
                    let degrees = whole(value, 0, 89, "A slope in degrees")? as u32;
                    let cos = crate::primitive::turn64(degrees, 360)[0];
                    slope = Some((compare, cos * cos));
                }
                "height" => {
                    if height.is_some() {
                        return Err(twice(t));
                    }
                    height = Some((compare, f64::from(bounded(value, "A height")?)));
                }
                _ => {
                    return Err(t.error(
                        ErrorCode::Syntax,
                        format!("A rule tests `slope` or `height`, not `{name}`"),
                    ));
                }
            }
        }
        let last = tokens[tokens.len() - 1];
        let key = key.ok_or_else(|| last.end_error("Expected `key=` for `rule`".to_owned()))?;
        if slope.is_none() && height.is_none() {
            return Err(last.end_error(
                "A rule needs a condition: `slope>D`, `slope<D`, `height>H` or `height<H`"
                    .to_owned(),
            ));
        }
        return Ok(PaintDef::Rule { key, slope, height });
    }
    let (mut width, mut points): (Option<f32>, Option<Vec<[f32; 2]>>) = (None, None);
    for &t in &tokens[1..] {
        if let Some(value) = t.text.strip_prefix("width=") {
            if width.is_some() {
                return Err(twice(t));
            }
            let value = Token {
                text: value,
                pos: t.at("width=".len()),
            };
            let w = bounded(value, "A width")?;
            if w <= 0.0 {
                return Err(value.error(
                    ErrorCode::InvalidArgument,
                    format!("A width is more than 0, not `{}`", value.text),
                ));
            }
            width = Some(w);
        } else if t.text.starts_with("key=") {
            if key.is_some() {
                return Err(twice(t));
            }
            key = Some(key_option(t)?);
        } else if let Some(value) = t.text.strip_prefix("points=") {
            if points.is_some() {
                return Err(twice(t));
            }
            points = Some(vec![pair(Token {
                text: value,
                pos: t.at("points=".len()),
            })?]);
        } else if let Some(list) = points.as_mut().filter(|_| !t.text.contains('=')) {
            if list.len() == MAX_POINTS {
                return Err(t.error(
                    ErrorCode::LimitExceeded,
                    format!("A path has at most {MAX_POINTS} points"),
                ));
            }
            list.push(pair(t)?);
        } else {
            return Err(t.error(
                ErrorCode::Syntax,
                format!(
                    "Expected `key=`, `width=` or `points=X,Z X,Z ...` for `path`, not `{}`",
                    t.text
                ),
            ));
        }
    }
    let last = tokens[tokens.len() - 1];
    let key = key.ok_or_else(|| last.end_error("Expected `key=` for `path`".to_owned()))?;
    let points = points
        .ok_or_else(|| last.end_error("Expected `points=X,Z X,Z ...` for `path`".to_owned()))?;
    Ok(PaintDef::Path {
        key,
        width: width.unwrap_or(1.0),
        points,
    })
}

/// `water level=H key=K`.
fn water_line<'a>(node: &Node<'a>) -> Parsed<(f32, (char, Token<'a>))> {
    let tokens = &node.line.tokens;
    super::no_children(node, "`water`")?;
    let (mut level, mut key) = (None, None);
    for &t in &tokens[1..] {
        if let Some(value) = t.text.strip_prefix("level=").filter(|_| level.is_none()) {
            level = Some(bounded(
                Token {
                    text: value,
                    pos: t.at("level=".len()),
                },
                "A water level",
            )?);
        } else if t.text.starts_with("key=") && key.is_none() {
            key = Some(key_option(t)?);
        } else {
            return Err(t.error(
                ErrorCode::Syntax,
                format!(
                    "Expected `level=` and `key=` for `water`, once each, not `{}`",
                    t.text
                ),
            ));
        }
    }
    let last = tokens[tokens.len() - 1];
    let level = level.ok_or_else(|| last.end_error("Expected `level=` for `water`".to_owned()))?;
    let key = key.ok_or_else(|| last.end_error("Expected `key=` for `water`".to_owned()))?;
    Ok((level, key))
}

/// `borders dither=bayer2|bayer4`: the side of the sub-quads.
fn borders_line(node: &Node) -> Parsed<u32> {
    let tokens = &node.line.tokens;
    super::no_children(node, "`borders`")?;
    let invalid = |t: Token| {
        t.error(
            ErrorCode::Syntax,
            "Expected `borders dither=bayer2` or `borders dither=bayer4`",
        )
    };
    let [_, t] = tokens[..] else {
        return Err(invalid(*tokens.get(2).unwrap_or(&tokens[0])));
    };
    match t.text {
        "dither=bayer2" => Ok(2),
        "dither=bayer4" => Ok(4),
        _ => Err(invalid(t)),
    }
}

/// `chunk=N`: a whole side in cells, such that the chunks of a terrain of `size` are
/// at most [`MAX_NODES`](crate::model::MAX_NODES) less its root node.
fn chunk_side(token: Token, size: [u32; 2]) -> Parsed<u32> {
    let n = whole(token, 1, u64::from(u32::MAX), "A chunk's side")?;
    let count = size.map(|s| u64::from(s).div_ceil(n));
    if count[0] * count[1] >= crate::model::MAX_NODES as u64 {
        return Err(token.error(
            ErrorCode::LimitExceeded,
            format!(
                "Chunks of {n} cells make more glb nodes than the limit of {}",
                crate::model::MAX_NODES
            ),
        ));
    }
    Ok(n as u32)
}
