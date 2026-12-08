//! `grid NAME WxH [palette=P]` (#21): a 2D grid of keys, written as a one-layer
//! spritebox sprite, that `extrude` stands up as voxels and `lathe` turns into a
//! solid of revolution.

use std::collections::HashMap;

use super::derive::{Built, Context};
use super::lex::{Node, Token};
use super::{Header, MAX_EXACT_SIDE, Parsed, Parser, check_name, duplicate, first_error, size};
use crate::palette::Palette;
use crate::primitive::{
    Group, Kind, MAX_SEGMENTS, MIN_SEGMENTS, NO_FACES, Shape, ShapeModel, bounds,
};
use crate::voxel::VoxelModel;
use crate::{Error, ErrorCode};

/// A grid as written.
pub(crate) struct GridDef<'a> {
    pub name: Token<'a>,
    /// `[width, height]`.
    pub size: [u32; 2],
    pub palette: Option<Token<'a>>,
    /// Each row with its index from the top.
    pub rows: Vec<(usize, Token<'a>)>,
    /// Whether its rows had no error: only then is the grid made.
    pub body_ok: bool,
}

/// A grid once its keys are found in its palette.
pub(crate) struct Grid {
    pub size: [u32; 2],
    pub palette: usize,
    /// Row by row from the top: 0 for empty, else the key's index in the palette plus
    /// one. Fully transparent keys are empty.
    pub cells: Vec<u16>,
}

/// How a grid becomes a model.
#[derive(Clone, Copy)]
pub(crate) enum Make {
    Extrude(u32),
    Lathe(u32),
}

impl<'a> Parser<'a, '_> {
    /// `grid NAME WxH [palette=P]` with `H` rows of `W` keys.
    pub(super) fn grid(&mut self, node: &Node<'a>) -> Parsed<()> {
        let mut header = Header::new(node, "grid")?;
        let name = header.name;
        let size_token = *header.args.first().ok_or_else(|| {
            name.end_error("Expected the grid's size after its name, such as `8x6`".to_owned())
        })?;
        if let Some(extra) = header.args.get(1) {
            return Err(extra.error(
                ErrorCode::Syntax,
                format!("Unexpected `{}` after the grid's size", extra.text),
            ));
        }
        let [width, height]: [u32; 2] = size(
            size_token,
            self.limits.max_voxel_side.min(MAX_EXACT_SIDE),
            "8x6",
        )?;
        // A grid's cells are held as voxels are: they count toward `max_voxels`, once
        // the grid resolves; one grid alone must fit.
        let cells = u64::from(width) * u64::from(height);
        let fits = usize::try_from(cells)
            .ok()
            .and_then(|c| c.checked_mul(2))
            .is_some_and(|bytes| bytes <= isize::MAX as usize);
        if !fits || cells > self.limits.max_voxels {
            return Err(size_token.error(
                ErrorCode::LimitExceeded,
                format!(
                    "With grid `{}`, the document has more voxels than the limit of {}",
                    name.text, self.limits.max_voxels
                ),
            ));
        }
        let palette = header
            .option("palette")
            .map(|p| check_name(p).map(|_| p))
            .transpose();
        let rest = header.finish("grid", "`palette=`");
        first_error([palette.as_ref().err(), rest.as_ref().err()])?;
        let palette = palette?;
        let found = self.errors.found();
        let mut rows = Vec::new();
        for child in &node.children {
            let tokens = &child.line.tokens;
            let row = tokens[0];
            if rows.len() == height as usize {
                self.errors.push(row.error(
                    ErrorCode::SizeMismatch,
                    format!("A grid has more than {height} rows; it is {height} high"),
                ));
                break;
            }
            if row.text == "layer" {
                self.errors.push(row.error(
                    ErrorCode::Syntax,
                    "A grid has rows of keys, as a one-layer sprite, without `layer`",
                ));
                continue;
            }
            if let Some(extra) = tokens.get(1) {
                self.errors.push(extra.error(
                    ErrorCode::Syntax,
                    "A row of a grid is one word of keys, without spaces",
                ));
                continue;
            }
            if let Err(e) = super::no_children(child, "a row of a grid") {
                self.errors.push(e);
            }
            let length = row.text.chars().count();
            if length != width as usize {
                let at = if length > width as usize {
                    row.at(width as usize)
                } else {
                    row.end()
                };
                self.errors.push(Error::at(
                    at,
                    ErrorCode::SizeMismatch,
                    format!("A row has {length} keys; the grid is {width} wide"),
                ));
            }
            rows.push((rows.len(), row));
        }
        if rows.len() < height as usize {
            self.errors.push(node.line.first().error(
                ErrorCode::SizeMismatch,
                format!("The grid has {} rows; it is {height} high", rows.len()),
            ));
        }
        self.grids.push(GridDef {
            name,
            size: [width, height],
            palette,
            rows,
            body_ok: self.errors.found() == found,
        });
        Ok(())
    }

    /// The grids by name, `None` for those with errors, which are reported.
    pub(super) fn resolve_grids(
        &mut self,
        index: &HashMap<&str, usize>,
        palettes: &[Palette],
        written: &std::collections::HashSet<&str>,
    ) -> HashMap<&'a str, Option<Grid>> {
        let mut out: HashMap<&'a str, Option<Grid>> = HashMap::new();
        let mut first: HashMap<&str, crate::Position> = HashMap::new();
        for def in &self.grids {
            if let Some(&pos) = first.get(def.name.text) {
                self.errors
                    .push(duplicate(def.name, "Grid", pos, self.names));
                continue;
            }
            first.insert(def.name.text, def.name.pos);
            // Without `palette=`, the document's one palette, as spritebox takes it.
            let p = match def.palette {
                Some(t) => match index.get(t.text) {
                    Some(&p) => Some(p),
                    None => {
                        if !written.contains(t.text) {
                            self.errors.push(t.error(
                                ErrorCode::UnknownName,
                                format!("Unknown palette `{}`", t.text),
                            ));
                        }
                        None
                    }
                },
                None if self.palettes.len() == 1 => index.get(self.palettes[0].name.text).copied(),
                None => {
                    self.errors.push(def.name.end_error(
                        "Expected `palette=NAME`: the document has more than one palette, or none"
                            .to_owned(),
                    ));
                    None
                }
            };
            let grid = p.and_then(|p| {
                let palette = &palettes[p];
                if palette.keys.len() >= u16::MAX as usize {
                    self.errors.push(def.name.error(
                        ErrorCode::LimitExceeded,
                        format!(
                            "Palette `{}` has more than {} keys, the most a grid can use",
                            palette.name,
                            u16::MAX - 1
                        ),
                    ));
                    return None;
                }
                let [w, h] = def.size;
                // Counted when the grid is made, so that a grid with errors takes
                // nothing from the budget.
                let total = self.voxels.saturating_add(u64::from(w) * u64::from(h));
                let mut made = def.body_ok;
                if made && total > self.limits.max_voxels {
                    // As for voxel models: not told again past an earlier error.
                    if self.errors.found() == 0 {
                        self.errors.push(def.name.error(
                            ErrorCode::LimitExceeded,
                            format!(
                                "With grid `{}`, the document has more voxels than the limit of {}",
                                def.name.text, self.limits.max_voxels
                            ),
                        ));
                    }
                    // Not made, but its keys are still checked.
                    made = false;
                }
                let mut cells = if made {
                    vec![0u16; w as usize * h as usize]
                } else {
                    Vec::new()
                };
                let mut ok = true;
                for &(y, row) in &def.rows {
                    for (x, key) in row.text.chars().enumerate() {
                        if key == '.' {
                            continue;
                        }
                        let Some(k) = palette.keys.iter().position(|&(pk, _)| pk == key) else {
                            if self.errors.keeps(Some(row.at(x))) {
                                self.errors.push(Error::at(
                                    row.at(x),
                                    ErrorCode::UnknownName,
                                    format!("Key `{key}` is not in palette `{}`", palette.name),
                                ));
                            }
                            ok = false;
                            continue;
                        };
                        if palette.keys[k].1.a == 0 || x >= w as usize {
                            continue;
                        }
                        if made {
                            cells[y * w as usize + x] = k as u16 + 1;
                        }
                    }
                }
                let ok = ok && made;
                if ok {
                    self.voxels = total;
                }
                ok.then_some(Grid {
                    size: def.size,
                    palette: p,
                    cells,
                })
            });
            out.insert(def.name.text, grid);
        }
        out
    }
}

/// The model `make` builds from `grid`, named `name`.
pub(super) fn make(
    grid: &Grid,
    how: Make,
    name: &str,
    token: Token,
    ctx: &Context,
) -> Result<Built, Error> {
    let [w, h] = grid.size.map(|s| s as usize);
    let palette = &ctx.palettes[grid.palette];
    match how {
        Make::Extrude(depth) => {
            let depth = depth as usize;
            let dims = [w, h, depth];
            let count = super::derive::check_box(dims, token, ctx)?;
            let mut cells = vec![0u16; count];
            for y in 0..h {
                for x in 0..w {
                    // Rows run down from the top.
                    let cell = grid.cells[(h - 1 - y) * w + x];
                    for z in 0..depth {
                        cells[(y * depth + z) * w + x] = cell;
                    }
                }
            }
            Ok(Built::Voxels(VoxelModel {
                name: name.to_owned(),
                size: [w as u32, depth as u32, h as u32],
                palette: grid.palette,
                origin: [w as f32 / 2.0, 0.0, depth as f32 / 2.0],
                unit: 1.0 / 16.0,
                cells,
                keys: palette.keys.iter().map(|&(k, _)| k).collect(),
                ao: false,
                wind: None,
            }))
        }
        Make::Lathe(segments) => {
            // Each row's radius and key: its outermost cell, from the axis at the left.
            let ring = |y: usize| -> Option<(usize, u16)> {
                let row = &grid.cells[(h - 1 - y) * w..(h - y) * w];
                row.iter().rposition(|&c| c != 0).map(|x| (x + 1, row[x]))
            };
            let mut runs: Vec<(usize, usize, usize, u16)> = Vec::new();
            for y in 0..h {
                let Some((radius, cell)) = ring(y) else {
                    continue;
                };
                match runs.last_mut() {
                    Some(last) if last.0 + last.1 == y && last.2 == radius && last.3 == cell => {
                        last.1 += 1;
                    }
                    _ => runs.push((y, 1, radius, cell)),
                }
            }
            if runs.is_empty() {
                return Err(token.error(
                    ErrorCode::InvalidArgument,
                    "`lathe` needs a grid with a key that is not empty",
                ));
            }
            let mut used = vec![false; palette.keys.len()];
            for r in &runs {
                used[r.3 as usize - 1] = true;
            }
            let keys: Vec<char> = palette
                .keys
                .iter()
                .zip(&used)
                .filter(|(_, u)| **u)
                .map(|(&(k, _), _)| k)
                .collect();
            // Where two rings touch, a cap the other ring covers is inside the solid:
            // it is left out, so that translucent rings show no inner disk.
            let touching = |a: usize, b: usize| runs[a].0 + runs[a].1 == runs[b].0;
            let shapes: Vec<Shape> = runs
                .iter()
                .enumerate()
                .map(|(i, &(y, height, radius, cell))| {
                    let key = palette.keys[cell as usize - 1].0;
                    let k = keys.iter().position(|&c| c == key).unwrap_or(0) as u16;
                    let mut slots = [k; Group::ALL.len()];
                    if i + 1 < runs.len() && touching(i, i + 1) && runs[i + 1].2 >= radius {
                        slots[0] = NO_FACES;
                    }
                    if i > 0 && touching(i - 1, i) && runs[i - 1].2 >= radius {
                        slots[1] = NO_FACES;
                    }
                    Shape {
                        kind: Kind::Cylinder {
                            radius: radius as f32,
                            height: height as f32,
                            segments,
                        },
                        at: [0.0, y as f32, 0.0],
                        keys: slots,
                        place: None,
                        smooth: None,
                        wind: None,
                    }
                })
                .collect();
            let bounds = bounds(&shapes);
            // The pivot is the foot of the axis, even when an odd number of segments
            // makes the box lopsided around it.
            let origin = [0.0, bounds.0[1], 0.0];
            Ok(Built::Shapes(ShapeModel {
                name: name.to_owned(),
                palette: grid.palette,
                origin,
                unit: 1.0 / 16.0,
                shapes,
                uses: Vec::new(),
                pivots: Vec::new(),
                keys,
                bounds,
            }))
        }
    }
}

/// `extrude(depth)` or `lathe(segments)`, the step after `grid:NAME`.
pub(super) fn make_step(token: Token, side: u32) -> Parsed<Make> {
    let (name, arg) = token
        .text
        .strip_suffix(')')
        .and_then(|t| t.split_once('('))
        .unwrap_or((token.text, ""));
    let arg_token = Token {
        text: arg.trim(),
        pos: token.at(name.chars().count() + 1),
    };
    let number = || {
        arg_token
            .text
            .parse::<u32>()
            .ok()
            .filter(|_| arg_token.text.bytes().all(|b| b.is_ascii_digit()))
    };
    match name {
        "extrude" => match number() {
            Some(n) if (1..=side).contains(&n) => Ok(Make::Extrude(n)),
            _ => Err(arg_token.error(
                ErrorCode::InvalidArgument,
                format!(
                    "`extrude` takes a depth of 1 to {side} voxels, such as `extrude(2)`, not `{}`",
                    token.text
                ),
            )),
        },
        "lathe" => match number() {
            Some(n) if (MIN_SEGMENTS..=MAX_SEGMENTS).contains(&n) => Ok(Make::Lathe(n)),
            _ => Err(arg_token.error(
                ErrorCode::InvalidArgument,
                format!(
                    "`lathe` takes {MIN_SEGMENTS} to {MAX_SEGMENTS} segments, such as `lathe(12)`, not `{}`",
                    token.text
                ),
            )),
        },
        _ => Err(token.error(
            ErrorCode::Syntax,
            format!(
                "Expected `extrude(DEPTH)` or `lathe(SEGMENTS)` after a grid, not `{}`",
                token.text
            ),
        )),
    }
}
