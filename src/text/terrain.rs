//! `terrain NAME WxD palette=P` (#24): a heightmap written as a grid of heights at
//! the cells' corners, painted with a grid of keys, one per cell.

use std::collections::{HashMap, HashSet};

use super::lex::{Node, Token};
use super::{
    Header, MAX_EXACT_SIDE, MAX_UNIT, MIN_UNIT, Parsed, Parser, check_name, first_error, length,
    palette_key, size,
};
use crate::palette::Palette;
use crate::terrain::{Terrain, TerrainStyle};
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
    /// `key=`: the key of the cells that no `paint` row covers.
    pub key: Option<(char, Token<'a>)>,
    /// The `heights` rows, from the back, each with its index.
    pub heights: Option<Vec<(usize, Token<'a>)>>,
    /// The `paint` rows, from the back, each with its index.
    pub paint: Option<Vec<(usize, Token<'a>)>>,
    /// Whether its blocks had no error: only then is the terrain made.
    pub body_ok: bool,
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
    /// `terrain NAME WxD palette=P [cell=] [step=] [style=] [skirt=] [key=]` with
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
            self.limits.max_voxel_side.min(MAX_EXACT_SIDE),
            "16x16",
        )?;
        // A terrain's corners are held as a grid's cells are: they count toward
        // `max_voxels` once the terrain is made; one terrain alone must fit.
        let corners = (u64::from(width) + 1) * (u64::from(depth) + 1);
        let fits = usize::try_from(corners)
            .ok()
            .and_then(|c| c.checked_mul(8))
            .is_some_and(|bytes| bytes <= isize::MAX as usize);
        if !fits || corners > self.limits.max_voxels {
            return Err(size_token.error(
                ErrorCode::LimitExceeded,
                format!(
                    "With terrain `{}`, the document has more voxels than the limit of {}",
                    name.text, self.limits.max_voxels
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
            "`palette=`, `cell=`, `step=`, `style=`, `skirt=` or `key=`",
        );
        first_error([
            palette.as_ref().err(),
            cell.as_ref().err(),
            step.as_ref().err(),
            skirt.as_ref().err(),
            style.as_ref().err(),
            key.as_ref().err(),
            rest.as_ref().err(),
        ])?;
        let (Ok(palette), Ok(cell), Ok(step), Ok(skirt), Ok(style), Ok(key)) =
            (palette, cell, step, skirt, style, key)
        else {
            return Err(name.error(ErrorCode::Syntax, "Malformed terrain header"));
        };
        let found = self.errors.found();
        let mut heights: Option<(Vec<(usize, Token<'a>)>, Position)> = None;
        let mut paint: Option<(Vec<(usize, Token<'a>)>, Position)> = None;
        for child in &node.children {
            let first = child.line.first();
            let (slot, w, d, what) = match first.text {
                "heights" => (&mut heights, width + 1, depth + 1, "corner heights"),
                "paint" => (&mut paint, width, depth, "cell keys"),
                other => {
                    self.errors.push(first.error(
                        ErrorCode::Syntax,
                        format!("Unexpected `{other}` in a terrain; expected `heights` or `paint`"),
                    ));
                    continue;
                }
            };
            if let Some(extra) = child.line.tokens.get(1) {
                self.errors.push(extra.error(
                    ErrorCode::Syntax,
                    format!("Unexpected `{}` after `{}`", extra.text, first.text),
                ));
                continue;
            }
            if let Some((_, at)) = slot {
                let line = at.line;
                self.errors.push(first.error(
                    ErrorCode::DuplicateName,
                    format!("`{}` is already written on line {line}", first.text),
                ));
                continue;
            }
            let rows = rows(&mut self.errors, child, w, d, what);
            *slot = Some((rows, first.pos));
        }
        // Height characters are checked here: they need no palette.
        if let Some((rows, _)) = &heights {
            for &(_, row) in rows {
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
            key,
            heights: heights.map(|(r, _)| r),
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
            let total = self.voxels.saturating_add(corners);
            if total > self.limits.max_voxels {
                // As for voxel models: not told again past an earlier error.
                if self.errors.found() == 0 {
                    self.errors.push(def.name.error(
                        ErrorCode::LimitExceeded,
                        format!(
                            "With terrain `{}`, the document has more voxels than the limit of {}",
                            def.name.text, self.limits.max_voxels
                        ),
                    ));
                }
                out.push(None);
                continue;
            }
            self.voxels = total;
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
            if let Some(rows) = &def.heights {
                for &(z, row) in rows {
                    for (x, c) in row.text.chars().enumerate() {
                        if let Some(v) = height_value(c).filter(|_| x <= w && z <= d) {
                            heights[z * (w + 1) + x] = v as f32 * def.step;
                        }
                    }
                }
            }
            out.push(Some(Terrain {
                name: def.name.text.to_owned(),
                size: def.size,
                palette: p,
                cell: def.cell,
                style: def.style,
                skirt: def.skirt,
                heights,
                cells,
                keys: palette.keys.clone(),
            }));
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
