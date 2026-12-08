//! Heightmap terrain (#24): a grid of heights at the corners of square cells, each
//! cell painted with a palette key, meshed smooth, flat or terraced.
//!
//! Every step here is plain `f32` arithmetic in a fixed order, with no platform math
//! function but the square root, which IEEE 754 rounds exactly: a terrain gives the
//! same bytes on every platform.

use crate::mesh::Mesh;
use crate::model::Tri;
use crate::palette::PaletteTexture;
use crate::{Color, Error, ErrorCode, Limits, Result};

/// How a terrain's cells are meshed.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum TerrainStyle {
    /// Two triangles a cell with smooth normals: gentle hills. The default.
    Smooth,
    /// Two triangles a cell, each with its own flat normal: a low-poly look.
    Flat,
    /// Each cell a flat top at the height of its highest corner, with vertical sides
    /// where neighbors differ: a voxel-like look.
    Terraced,
}

impl TerrainStyle {
    /// The style's name in the text format: `smooth`, `flat` or `terraced`.
    pub fn as_str(self) -> &'static str {
        match self {
            TerrainStyle::Smooth => "smooth",
            TerrainStyle::Flat => "flat",
            TerrainStyle::Terraced => "terraced",
        }
    }
}

/// A heightmap terrain: `width` × `depth` square cells, a height at each of the
/// `(width + 1)` × `(depth + 1)` corners, and a palette key for each cell.
///
/// Cells run along X (the text's columns) and Z (its rows, from the back, -Z, to the
/// front, +Z), as a voxel model's levels do. The mesh is centered: its origin is the
/// middle of the grid at height 0.
///
/// ```
/// let document = meshbox::Document::parse(
///     "palette p\n  g #4f8a3a\nterrain hill 2x2 palette=p key=g\n  heights\n    000\n    010\n    000\n",
/// )?;
/// let hill = document.terrain("hill").unwrap();
/// assert_eq!(hill.size(), [2, 2]);
/// assert_eq!(hill.height(1, 1), Some(0.25));
/// assert_eq!(hill.key(0, 1), Some('g'));
/// # Ok::<(), meshbox::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Terrain {
    pub(crate) name: String,
    /// `[width, depth]` in cells.
    pub(crate) size: [u32; 2],
    pub(crate) palette: usize,
    /// The side of a cell in meters.
    pub(crate) cell: f32,
    pub(crate) style: TerrainStyle,
    /// How far the skirt reaches below the lowest height, in meters.
    pub(crate) skirt: Option<f32>,
    /// A height in meters at each corner, `x` fastest, rows from the back.
    pub(crate) heights: Vec<f32>,
    /// Each cell's key, as an index into `keys`, `x` fastest, rows from the back.
    pub(crate) cells: Vec<u16>,
    /// The palette's keys and colors, copied so that a terrain answers alone.
    pub(crate) keys: Vec<(char, Color)>,
    /// `water level= key=`: its height in meters and its key.
    pub(crate) water: Option<(f32, u16)>,
    /// `borders dither=`: the side of a dithered border cell's sub-quads, 2 or 4; 0
    /// for none.
    pub(crate) dither: u32,
    /// `chunk=`: the side in cells of the chunks its glb is split into.
    pub(crate) chunk: Option<u32>,
}

/// A terrain's corner heights, laid out as a physics engine's height field takes
/// them: what [`Document::terrain_heights`](crate::Document::terrain_heights) returns
/// and `meshbox render` writes as `terrain-NAME.heights`.
///
/// `heights` is row-major: `rows` rows from the back (-Z) to the front (+Z), each of
/// `columns` heights in meters from the left (-X) to the right (+X), so the height
/// of the corner `(x, z)` is `heights[z * columns + x]`. The field is centered on the
/// terrain's origin, as its mesh is, and `scale` is its size in meters: the width
/// along X, 1 (the heights are in meters already), and the depth along Z.
///
/// That is the order and orientation of Rapier's `HeightField`, whose matrix has a
/// row per Z and a column per X and whose scale is the field's whole size. With a
/// Rapier whose Parry takes an nalgebra matrix (Parry 0.25 and earlier),
/// `HeightField::new(DMatrix::from_row_slice(rows, columns, &heights), scale.into())`
/// stands where the mesh does; later Parry versions take the same rows and columns
/// in their own matrix type. The height field splits every cell along one
/// diagonal, the mesh along its shorter, so the two agree at the corners; a terraced
/// terrain's height field is the smooth surface through its corners.
///
/// ```
/// let document = meshbox::Document::parse(
///     "palette p\n  g #4f8a3a\nterrain hill 3x2 cell=2 step=1 palette=p key=g\n  heights\n    0000\n    0120\n    0000\n",
/// )?;
/// let grid = document.terrain_heights("hill").unwrap();
///
/// /// The description a Rapier height field is built from, without Rapier.
/// struct HeightField {
///     nrows: usize,
///     ncols: usize,
///     /// Column-major, as nalgebra's `DMatrix` keeps it.
///     data: Vec<f32>,
///     scale: [f32; 3],
/// }
/// let mut data = Vec::new();
/// for column in 0..grid.columns {
///     for row in 0..grid.rows {
///         data.push(grid.heights[row * grid.columns + column]);
///     }
/// }
/// let field = HeightField { nrows: grid.rows, ncols: grid.columns, data, scale: grid.scale };
/// assert_eq!((field.nrows, field.ncols), (3, 4));
/// assert_eq!(field.scale, [6.0, 1.0, 4.0]);
/// // The corner (x 2, z 1): 2 m high, 2 m right of and level with the center.
/// assert_eq!(field.data[2 * field.nrows + 1], 2.0);
/// # Ok::<(), meshbox::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct HeightGrid {
    /// Rows along Z: the terrain's depth in cells plus one.
    pub rows: usize,
    /// Columns along X: the terrain's width in cells plus one.
    pub columns: usize,
    /// `rows × columns` heights in meters, row-major, from the back left corner.
    pub heights: Vec<f32>,
    /// The field's size in meters: `[width, 1, depth]`.
    pub scale: [f32; 3],
}

impl HeightGrid {
    /// The heights as little-endian `f32`, row-major: the `terrain-NAME.heights` file.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.heights.iter().flat_map(|h| h.to_le_bytes()).collect()
    }
}

impl Terrain {
    /// The terrain's name.
    pub fn name(&self) -> &str {
        &self.name
    }
    /// `[width, depth]` in cells: along X and Z.
    pub fn size(&self) -> [u32; 2] {
        self.size
    }
    /// The side of one cell in meters. By default 1.
    pub fn cell(&self) -> f32 {
        self.cell
    }
    /// How the terrain is meshed.
    pub fn style(&self) -> TerrainStyle {
        self.style
    }
    /// How far the skirt hangs below the lowest height, in meters, if it has one.
    pub fn skirt(&self) -> Option<f32> {
        self.skirt
    }
    /// The terrain's pivot in cells, `[x, y, z]`: the middle of the grid, at height 0.
    pub fn origin(&self) -> [f32; 3] {
        [self.size[0] as f32 / 2.0, 0.0, self.size[1] as f32 / 2.0]
    }
    /// The index of the terrain's palette in
    /// [`Document::palettes`](crate::Document::palettes).
    pub fn palette_index(&self) -> usize {
        self.palette
    }
    /// The height in meters of the corner `(x, z)`, `x` from 0 to `width` and `z`
    /// from 0 (the back) to `depth`; `None` outside the grid.
    pub fn height(&self, x: u32, z: u32) -> Option<f32> {
        let [w, d] = self.size;
        (x <= w && z <= d).then(|| self.h(x as usize, z as usize))
    }
    /// The key of the cell `(x, z)`, `None` outside the grid.
    pub fn key(&self, x: u32, z: u32) -> Option<char> {
        let [w, d] = self.size;
        (x < w && z < d).then(|| self.keys[self.cell_key(x as usize, z as usize) as usize].0)
    }

    /// The water's level in meters and its key, if the terrain has water.
    pub fn water(&self) -> Option<(f32, char)> {
        self.water
            .map(|(level, key)| (level, self.keys[key as usize].0))
    }
    /// How many sub-quads a side a dithered border splits a cell into: 2 or 4, or
    /// `None` without `borders`.
    pub fn dither(&self) -> Option<u32> {
        (self.dither > 0).then_some(self.dither)
    }
    /// The side in cells of the chunks the terrain's glb is split into, if `chunk=`
    /// is given.
    pub fn chunk(&self) -> Option<u32> {
        self.chunk
    }
    /// How many chunks the glb has along X and Z, if it is split.
    pub fn chunk_count(&self) -> Option<[u32; 2]> {
        let n = self.chunk?;
        Some(self.size.map(|s| s.div_ceil(n)))
    }
    /// The corner heights as a grid for a physics engine: see [`HeightGrid`].
    pub fn height_grid(&self) -> HeightGrid {
        let [w, d] = self.size;
        HeightGrid {
            rows: d as usize + 1,
            columns: w as usize + 1,
            heights: self.heights.clone(),
            scale: [w as f32 * self.cell, 1.0, d as f32 * self.cell],
        }
    }
    /// Whether the cell `(x, z)` is under water: its lowest corner is below the
    /// water's level.
    pub fn is_under_water(&self, x: u32, z: u32) -> bool {
        let [w, d] = self.size;
        x < w && z < d && self.under_water(x as usize, z as usize)
    }

    pub(crate) fn height_at(&self, x: usize, z: usize) -> f32 {
        self.h(x, z)
    }

    pub(crate) fn main_diagonal_at(&self, x: usize, z: usize) -> bool {
        self.main_diagonal(x, z)
    }

    fn under_water(&self, x: usize, z: usize) -> bool {
        let Some((level, _)) = self.water else {
            return false;
        };
        let low = self
            .h(x, z)
            .min(self.h(x + 1, z))
            .min(self.h(x, z + 1))
            .min(self.h(x + 1, z + 1));
        low < level
    }

    fn h(&self, x: usize, z: usize) -> f32 {
        self.heights[z * (self.size[0] as usize + 1) + x]
    }

    fn cell_key(&self, x: usize, z: usize) -> u16 {
        self.cells[z * self.size[0] as usize + x]
    }

    /// A terraced cell's height: its highest corner.
    fn top(&self, x: usize, z: usize) -> f32 {
        self.h(x, z)
            .max(self.h(x + 1, z))
            .max(self.h(x, z + 1))
            .max(self.h(x + 1, z + 1))
    }

    /// The smooth normal at the corner `(x, z)`, from the slopes to its neighbors on
    /// each side, or to the one neighbor at an edge.
    fn corner_normal(&self, x: usize, z: usize) -> [f32; 3] {
        let [w, d] = self.size.map(|s| s as usize);
        let (x0, x1) = (x.saturating_sub(1), (x + 1).min(w));
        let (z0, z1) = (z.saturating_sub(1), (z + 1).min(d));
        let dx = (self.h(x1, z) - self.h(x0, z)) / ((x1 - x0) as f32 * self.cell);
        let dz = (self.h(x, z1) - self.h(x, z0)) / ((z1 - z0) as f32 * self.cell);
        normalize([-dx, 1.0, -dz])
    }

    /// Whether the cell's diagonal runs from its back left corner to its front right
    /// one: the shorter diagonal, that one on a tie.
    fn main_diagonal(&self, x: usize, z: usize) -> bool {
        // In `f64`, where the difference of two `f32` heights is exact.
        let h = |x, z| f64::from(self.h(x, z));
        let a = (h(x + 1, z + 1) - h(x, z)).abs();
        let b = (h(x + 1, z) - h(x, z + 1)).abs();
        a <= b
    }

    /// How many triangles the terrain meshes to, counted without keeping any.
    pub(crate) fn triangle_count(&self) -> u64 {
        let mut count = 0u64;
        self.each_face(&mut |_| count += 1);
        self.water_faces(&mut |_| count += 1);
        count
    }

    /// The lowest ground: the lowest corner, or the lowest terraced top.
    fn lowest(&self) -> f32 {
        let [w, d] = self.size.map(|s| s as usize);
        let mut lowest = f32::INFINITY;
        if self.style == TerrainStyle::Terraced {
            for z in 0..d {
                for x in 0..w {
                    lowest = lowest.min(self.top(x, z));
                }
            }
        } else {
            lowest = self.heights.iter().fold(lowest, |l, &h| l.min(h));
        }
        lowest
    }

    /// The box around the terrain in grid space, `(min, max)`, found from its heights
    /// without meshing it.
    pub(crate) fn extent(&self) -> ([f32; 3], [f32; 3]) {
        let mut low = match self.skirt {
            Some(depth) => self.lowest() - depth,
            None => self.lowest(),
        };
        let mut high = self
            .heights
            .iter()
            .fold(f32::NEG_INFINITY, |m, &h| m.max(h));
        // Water over any cell, whose level may be above the ground.
        if let Some((level, _)) = self.water {
            let [w, d] = self.size.map(|s| s as usize);
            if (0..d).any(|z| (0..w).any(|x| self.under_water(x, z))) {
                low = low.min(level);
                high = high.max(level);
            }
        }
        let [w, d] = self.size.map(|s| s as f32);
        ([0.0, low, 0.0], [w, high, d])
    }

    /// The terrain's triangles, opaque then translucent, in grid space: X and Z in
    /// cells from the back left corner, Y in meters.
    pub(crate) fn faces(&self) -> (Vec<Face>, Vec<Face>, Vec<Face>) {
        let (mut opaque, mut clear, mut water) = (Vec::new(), Vec::new(), Vec::new());
        self.each_face(&mut |f| {
            if self.keys[f.key as usize].1.a == 255 {
                opaque.push(f);
            } else {
                clear.push(f);
            }
        });
        self.water_faces(&mut |f| water.push(f));
        (opaque, clear, water)
    }

    /// Each triangle of the terrain in a fixed order: the cells' tops row by row, a
    /// terraced terrain's steps, then the skirt.
    fn each_face(&self, out: &mut dyn FnMut(Face)) {
        let [w, d] = self.size.map(|s| s as usize);
        for z in 0..d {
            for x in 0..w {
                self.cell_faces(x, z, out);
            }
        }
        if self.style == TerrainStyle::Terraced {
            for z in 0..d {
                for x in 0..w {
                    if x + 1 < w {
                        self.step_wall(x, z, true, out);
                    }
                    if z + 1 < d {
                        self.step_wall(x, z, false, out);
                    }
                }
            }
        }
        if let Some(depth) = self.skirt {
            self.skirt_walls(depth, out);
        }
    }

    /// For a cell at a border, when borders are dithered: the key of its first
    /// neighbor of another key, looking back, left, right then front, and which of
    /// those it is (0 to 3).
    fn border(&self, x: usize, z: usize) -> Option<(u16, u32)> {
        if self.dither == 0 {
            return None;
        }
        let [w, d] = self.size.map(|s| s as usize);
        let key = self.cell_key(x, z);
        let neighbors = [
            (z > 0).then(|| (x, z - 1)),
            (x > 0).then(|| (x - 1, z)),
            (x + 1 < w).then(|| (x + 1, z)),
            (z + 1 < d).then(|| (x, z + 1)),
        ];
        neighbors.iter().enumerate().find_map(|(side, n)| {
            let (nx, nz) = (*n)?;
            let other = self.cell_key(nx, nz);
            (other != key).then_some((other, side as u32))
        })
    }

    /// A border cell split into `n` × `n` sub-quads, each in the cell's key or, by an
    /// ordered dither that thins out away from the border, its neighbor's.
    fn dithered(&self, x: usize, z: usize, other: u16, side: u32, out: &mut dyn FnMut(Face)) {
        let n = self.dither;
        let key = self.cell_key(x, z);
        let terraced = self.style == TerrainStyle::Terraced;
        let h = |dx: usize, dz: usize| f64::from(self.h(x + dx, z + dz));
        let (h00, h10, h01, h11) = (h(0, 0), h(1, 0), h(0, 1), h(1, 1));
        let top = self.top(x, z);
        // A terraced top is split along the main diagonal, as undithered.
        let main = terraced || self.main_diagonal(x, z);
        // `a * (1 - t) + b * t`: exactly `a` and `b` at the ends.
        let mix = |a: f32, b: f32, t: f32| a * (1.0 - t) + b * t;
        let normals = if self.style == TerrainStyle::Smooth {
            Some([
                self.corner_normal(x, z),
                self.corner_normal(x + 1, z),
                self.corner_normal(x, z + 1),
                self.corner_normal(x + 1, z + 1),
            ])
        } else {
            None
        };
        let point = |i: u32, j: u32| -> ([f32; 3], [f32; 3]) {
            let (u, v) = (f64::from(i) / f64::from(n), f64::from(j) / f64::from(n));
            // On the cell's own two triangles, so that splitting it keeps its surface:
            // weights of its corners in `f64`, rounded once, exact at the corners.
            let y = if terraced {
                f64::from(top)
            } else if main {
                if u >= v {
                    (1.0 - u) * h00 + (u - v) * h10 + v * h11
                } else {
                    (1.0 - v) * h00 + (v - u) * h01 + u * h11
                }
            } else if u + v <= 1.0 {
                (1.0 - u - v) * h00 + u * h10 + v * h01
            } else {
                (1.0 - v) * h10 + (1.0 - u) * h01 + (u + v - 1.0) * h11
            } as f32;
            let (uf, vf) = (u as f32, v as f32);
            let normal = match normals {
                Some([n00, n10, n01, n11]) => normalize(
                    [0, 1, 2].map(|c| mix(mix(n00[c], n10[c], uf), mix(n01[c], n11[c], uf), vf)),
                ),
                None => [0.0, 1.0, 0.0],
            };
            ([x as f32 + uf, y, z as f32 + vf], normal)
        };
        // The sub-quads along the border, row by row from it: in row `k`, the
        // `(n - k) / 2` (rounded down) of lowest Bayer threshold take the neighbor's key:
        // half at the border, fewer further in.
        let mut swapped = vec![false; (n * n) as usize];
        for k in 0..n {
            let mut row: Vec<(u32, u32, u32)> = (0..n)
                .map(|s| {
                    let (i, j) = match side {
                        0 => (s, k),
                        1 => (k, s),
                        2 => (n - 1 - k, s),
                        _ => (s, n - 1 - k),
                    };
                    (crate::terrain_paint::bayer(n, i, j), i, j)
                })
                .collect();
            row.sort_unstable();
            for &(_, i, j) in row.iter().take(((n - k) / 2) as usize) {
                swapped[(j * n + i) as usize] = true;
            }
        }
        for j in 0..n {
            for i in 0..n {
                let k_used = if swapped[(j * n + i) as usize] {
                    other
                } else {
                    key
                };
                let c = [
                    point(i, j),
                    point(i, j + 1),
                    point(i + 1, j + 1),
                    point(i + 1, j),
                ];
                // Split along the cell's diagonal, which the sub-quads on it follow.
                let tris = if main {
                    [[0, 1, 2], [0, 2, 3]]
                } else {
                    [[0, 1, 3], [3, 1, 2]]
                };
                for t in tris {
                    let corners = t.map(|q| c[q].0);
                    let face = if terraced {
                        [0.0, 1.0, 0.0]
                    } else {
                        self.face_normal(corners)
                    };
                    let normals = match self.style {
                        TerrainStyle::Smooth => t.map(|q| c[q].1),
                        _ => [face; 3],
                    };
                    out(Face {
                        corners,
                        normals,
                        normal: face,
                        key: k_used,
                    });
                }
            }
        }
    }

    /// The water: a flat square at its level over each cell under it.
    fn water_faces(&self, out: &mut dyn FnMut(Face)) {
        let Some((level, key)) = self.water else {
            return;
        };
        let [w, d] = self.size.map(|s| s as usize);
        let up = [0.0, 1.0, 0.0];
        for z in 0..d {
            for x in 0..w {
                if !self.under_water(x, z) {
                    continue;
                }
                let (xf, zf) = (x as f32, z as f32);
                let p = |dx: f32, dz: f32| [xf + dx, level, zf + dz];
                for corners in [
                    [p(0.0, 0.0), p(0.0, 1.0), p(1.0, 1.0)],
                    [p(0.0, 0.0), p(1.0, 1.0), p(1.0, 0.0)],
                ] {
                    out(Face {
                        corners,
                        normals: [up; 3],
                        normal: up,
                        key,
                    });
                }
            }
        }
    }

    fn cell_faces(&self, x: usize, z: usize, out: &mut dyn FnMut(Face)) {
        if let Some((other, side)) = self.border(x, z) {
            self.dithered(x, z, other, side, out);
            return;
        }
        let key = self.cell_key(x, z);
        let (xf, zf) = (x as f32, z as f32);
        if self.style == TerrainStyle::Terraced {
            let y = self.top(x, z);
            let p = |dx: f32, dz: f32| [xf + dx, y, zf + dz];
            let up = [0.0, 1.0, 0.0];
            for corners in [
                [p(0.0, 0.0), p(0.0, 1.0), p(1.0, 1.0)],
                [p(0.0, 0.0), p(1.0, 1.0), p(1.0, 0.0)],
            ] {
                out(Face {
                    corners,
                    normals: [up; 3],
                    normal: up,
                    key,
                });
            }
            return;
        }
        // Corners as (dx, dz): back left, front left, front right, back right.
        let tris: [[(usize, usize); 3]; 2] = if self.main_diagonal(x, z) {
            [[(0, 0), (0, 1), (1, 1)], [(0, 0), (1, 1), (1, 0)]]
        } else {
            [[(0, 0), (0, 1), (1, 0)], [(1, 0), (0, 1), (1, 1)]]
        };
        for t in tris {
            let corners =
                t.map(|(dx, dz)| [(x + dx) as f32, self.h(x + dx, z + dz), (z + dz) as f32]);
            let normal = self.face_normal(corners);
            let normals = match self.style {
                TerrainStyle::Smooth => t.map(|(dx, dz)| self.corner_normal(x + dx, z + dz)),
                _ => [normal; 3],
            };
            out(Face {
                corners,
                normals,
                normal,
                key,
            });
        }
    }

    /// The unit normal of a triangle in grid space, measured in meters.
    fn face_normal(&self, c: [[f32; 3]; 3]) -> [f32; 3] {
        let m = |p: [f32; 3]| [p[0] * self.cell, p[1], p[2] * self.cell];
        let [a, b, e] = c.map(m);
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [e[0] - a[0], e[1] - a[1], e[2] - a[2]];
        normalize([
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ])
    }

    /// The vertical side between a terraced cell and its neighbor along X (`along_x`)
    /// or Z, when their heights differ: it faces the lower cell, in the higher one's
    /// key.
    fn step_wall(&self, x: usize, z: usize, along_x: bool, out: &mut dyn FnMut(Face)) {
        let (nx, nz) = if along_x { (x + 1, z) } else { (x, z + 1) };
        let (a, b) = (self.top(x, z), self.top(nx, nz));
        if a == b {
            return;
        }
        let key = if a > b {
            self.cell_key(x, z)
        } else {
            self.cell_key(nx, nz)
        };
        let (low, high) = (a.min(b), a.max(b));
        // The wall faces +X or +Z when the first cell is the higher one.
        let facing = if along_x {
            if a > b { Facing::PosX } else { Facing::NegX }
        } else if a > b {
            Facing::PosZ
        } else {
            Facing::NegZ
        };
        let at = if along_x { nx as f32 } else { nz as f32 };
        let from = if along_x { z as f32 } else { x as f32 };
        wall(facing, at, from, from + 1.0, [high, high], low, key, out);
    }

    /// The skirt: a wall down from every edge of the grid to `depth` meters below its
    /// lowest height, in the key of the cell at that edge.
    fn skirt_walls(&self, depth: f32, out: &mut dyn FnMut(Face)) {
        let [w, d] = self.size.map(|s| s as usize);
        let terraced = self.style == TerrainStyle::Terraced;
        let floor = self.lowest() - depth;
        // The heights of an edge's two ends over the cell at (x, z).
        let ends = |x: usize, z: usize, (x0, z0): (usize, usize), (x1, z1): (usize, usize)| {
            if terraced {
                let y = self.top(x, z);
                [y, y]
            } else {
                [self.h(x0, z0), self.h(x1, z1)]
            }
        };
        for x in 0..w {
            let back = ends(x, 0, (x, 0), (x + 1, 0));
            let key = self.cell_key(x, 0);
            wall(
                Facing::NegZ,
                0.0,
                x as f32,
                x as f32 + 1.0,
                back,
                floor,
                key,
                out,
            );
            let front = ends(x, d - 1, (x, d), (x + 1, d));
            let key = self.cell_key(x, d - 1);
            wall(
                Facing::PosZ,
                d as f32,
                x as f32,
                x as f32 + 1.0,
                front,
                floor,
                key,
                out,
            );
        }
        for z in 0..d {
            let left = ends(0, z, (0, z), (0, z + 1));
            let key = self.cell_key(0, z);
            wall(
                Facing::NegX,
                0.0,
                z as f32,
                z as f32 + 1.0,
                left,
                floor,
                key,
                out,
            );
            let right = ends(w - 1, z, (w, z), (w, z + 1));
            let key = self.cell_key(w - 1, z);
            wall(
                Facing::PosX,
                w as f32,
                z as f32,
                z as f32 + 1.0,
                right,
                floor,
                key,
                out,
            );
        }
    }

    /// The point `p` of grid space in meters from the terrain's origin.
    fn position(&self, p: [f32; 3]) -> [f32; 3] {
        let [w, d] = self.size.map(|s| s as f32 / 2.0);
        [(p[0] - w) * self.cell, p[1], (p[2] - d) * self.cell]
    }
}

/// A triangle of a terrain in grid space: its corners, their normals, its own unit
/// normal and its key.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Face {
    pub corners: [[f32; 3]; 3],
    pub normals: [[f32; 3]; 3],
    pub normal: [f32; 3],
    pub key: u16,
}

/// Which way a vertical wall faces.
#[derive(Clone, Copy)]
enum Facing {
    NegX,
    PosX,
    NegZ,
    PosZ,
}

/// A vertical wall facing `facing`, in the plane `at` along its axis, from `from` to
/// `to` along the other (Z for an X wall, X for a Z wall), with its top at `tops` at
/// those two ends and its foot at `floor`. A triangle whose top end is at the floor
/// has no area and is left out.
#[allow(clippy::too_many_arguments)]
fn wall(
    facing: Facing,
    at: f32,
    from: f32,
    to: f32,
    tops: [f32; 2],
    floor: f32,
    key: u16,
    out: &mut dyn FnMut(Face),
) {
    type Point = fn(f32, f32, f32) -> [f32; 3];
    let (normal, point): ([f32; 3], Point) = match facing {
        Facing::NegX => ([-1.0, 0.0, 0.0], |a, s, y| [a, y, s]),
        Facing::PosX => ([1.0, 0.0, 0.0], |a, s, y| [a, y, s]),
        Facing::NegZ => ([0.0, 0.0, -1.0], |a, s, y| [s, y, a]),
        Facing::PosZ => ([0.0, 0.0, 1.0], |a, s, y| [s, y, a]),
    };
    // Counter-clockwise seen from the side it faces: along +X for +Z, along -Z for
    // +X, and the other way for the negative sides.
    let forward = matches!(facing, Facing::PosZ | Facing::NegX);
    let (s0, s1, t0, t1) = if forward {
        (from, to, tops[0], tops[1])
    } else {
        (to, from, tops[1], tops[0])
    };
    let foot0 = point(at, s0, floor);
    let foot1 = point(at, s1, floor);
    let top1 = point(at, s1, t1);
    let top0 = point(at, s0, t0);
    if t1 != floor {
        out(Face {
            corners: [foot0, foot1, top1],
            normals: [normal; 3],
            normal,
            key,
        });
    }
    if t0 != floor {
        out(Face {
            corners: [foot0, top1, top0],
            normals: [normal; 3],
            normal,
            key,
        });
    }
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if length == 0.0 || !length.is_finite() {
        return [0.0, 1.0, 0.0];
    }
    v.map(|c| c / length)
}

fn too_many(terrain: &Terrain, limits: &Limits) -> Error {
    Error::new(
        ErrorCode::LimitExceeded,
        format!(
            "Terrain `{}` meshes to more triangles than the limit of {}",
            terrain.name, limits.max_triangles
        ),
    )
}

/// The terrain's mesh: positions in meters from its origin, opaque triangles first,
/// vertices of equal position, normal and UV welded. `vertices` counts the welded
/// vertices against [`Limits::max_vertices`].
pub(crate) fn mesh(
    terrain: &Terrain,
    texture: Option<&PaletteTexture>,
    limits: &Limits,
    vertices: &mut u64,
) -> Result<Mesh> {
    if terrain.triangle_count() > limits.max_triangles {
        return Err(too_many(terrain, limits));
    }
    let (opaque, clear, water) = terrain.faces();
    layout(terrain, texture, limits, vertices, &opaque, &clear, &water)
}

/// The chunk of a face in grid space: that of its centroid, within the grid.
fn chunk_of(face: &Face, side: u32, count: [u32; 2]) -> usize {
    let at = |axis: usize, n: u32| {
        // In f64, so that a centroid near a chunk edge far from the origin does not
        // round onto it.
        let sum: f64 = face.corners.iter().map(|c| f64::from(c[axis])).sum();
        ((sum / 3.0).max(0.0) / f64::from(side)).min(f64::from(n - 1)) as u32
    };
    (at(2, count[1]) * count[0] + at(0, count[0])) as usize
}

/// A chunk of a terrain: where it is, `[x, z]` in chunks, and its mesh.
pub(crate) type Chunk = ([u32; 2], Mesh);

/// The meshes of a `chunk=` terrain's chunks, row by row from the back, each with
/// its chunk `[x, z]`: the faces of the whole mesh, each in the chunk of its
/// centroid, at the same positions, so that chunks meet without cracks. `None` for
/// a terrain without chunks.
pub(crate) fn chunks(
    terrain: &Terrain,
    texture: Option<&PaletteTexture>,
    limits: &Limits,
    vertices: &mut u64,
) -> Result<Option<Vec<Chunk>>> {
    let (Some(side), Some(count)) = (terrain.chunk, terrain.chunk_count()) else {
        return Ok(None);
    };
    if terrain.triangle_count() > limits.max_triangles {
        return Err(too_many(terrain, limits));
    }
    type Bucket = (Vec<Face>, Vec<Face>, Vec<Face>);
    let mut buckets: Vec<Bucket> = (0..count[0] as usize * count[1] as usize)
        .map(|_| Default::default())
        .collect();
    let (opaque, clear, water) = terrain.faces();
    for f in opaque {
        buckets[chunk_of(&f, side, count)].0.push(f);
    }
    for f in clear {
        buckets[chunk_of(&f, side, count)].1.push(f);
    }
    for f in water {
        buckets[chunk_of(&f, side, count)].2.push(f);
    }
    let mut out = Vec::with_capacity(buckets.len());
    for (i, (o, c, w)) in buckets.iter().enumerate() {
        let at = [i as u32 % count[0], i as u32 / count[0]];
        out.push((at, layout(terrain, texture, limits, vertices, o, c, w)?));
    }
    Ok(Some(out))
}

/// A mesh of the faces `opaque`, `clear` and `water`, in that order.
fn layout(
    terrain: &Terrain,
    texture: Option<&PaletteTexture>,
    limits: &Limits,
    vertices: &mut u64,
    opaque: &[Face],
    clear: &[Face],
    water: &[Face],
) -> Result<Mesh> {
    let uvs: Vec<[f32; 2]> = terrain
        .keys
        .iter()
        .map(|&(key, _)| {
            texture
                .and_then(|t| t.uv_of(terrain.palette, key))
                .unwrap_or([0.0, 0.0])
        })
        .collect();
    let count = (opaque.len() + clear.len() + water.len()) * 3;
    let mut mesh = Mesh {
        positions: Vec::with_capacity(count),
        normals: Vec::with_capacity(count),
        uvs: Vec::with_capacity(count),
        indices: Vec::with_capacity(count),
        ..Mesh::default()
    };
    for (i, face) in opaque.iter().chain(clear).chain(water).enumerate() {
        if i == opaque.len() {
            mesh.translucent_start = mesh.indices.len();
        }
        for (&c, &n) in face.corners.iter().zip(&face.normals) {
            mesh.indices.push(mesh.positions.len() as u32);
            // Without -0, which welding takes for 0: equal bytes in every chunk.
            mesh.positions.push(terrain.position(c).map(|v| v + 0.0));
            mesh.normals.push(n.map(|v| v + 0.0));
            mesh.uvs.push(uvs[face.key as usize]);
        }
    }
    if clear.is_empty() && water.is_empty() {
        mesh.translucent_start = mesh.indices.len();
    }
    // The water comes last, apart, with a material of its own.
    mesh.water = water.len() * 3;
    mesh.naive_triangles = mesh.indices.len() as u64 / 3;
    mesh.weld();
    *vertices += mesh.positions.len() as u64;
    if *vertices > limits.max_vertices {
        return Err(Error::new(
            ErrorCode::LimitExceeded,
            format!(
                "With terrain `{}`, the meshes have more vertices than the limit of {}",
                terrain.name, limits.max_vertices
            ),
        ));
    }
    Ok(mesh)
}

/// The terrain's triangles for a preview, in cells (heights divided by the cell's
/// side), opaque then translucent; `None` past `max`.
pub(crate) fn triangles(
    terrain: &Terrain,
    palette: &crate::Palette,
    max: u64,
) -> Option<(Vec<Tri>, Vec<Tri>)> {
    if terrain.triangle_count() > max {
        return None;
    }
    let (opaque, clear, water) = terrain.faces();
    let tri = |f: &Face| {
        let (key, color) = terrain.keys[f.key as usize];
        Tri {
            corners: f.corners.map(|c| [c[0], c[1] / terrain.cell, c[2]]),
            normal: f.normal,
            color,
            look: palette.look(key),
            ao: [3; 3],
        }
    };
    // Water is drawn as water, whatever its key's material, as in the glb.
    let water_tri = |f: &Face| Tri {
        look: Default::default(),
        ..tri(f)
    };
    Some((
        opaque.iter().map(tri).collect(),
        clear
            .iter()
            .map(tri)
            .chain(water.iter().map(water_tri))
            .collect(),
    ))
}

/// The box around a terrain in cells, as its preview draws it: `(min, max)`.
pub(crate) fn preview_box(terrain: &Terrain) -> ([f32; 3], [f32; 3]) {
    let (min, max) = terrain.extent();
    (
        [min[0], min[1] / terrain.cell, min[2]],
        [max[0], max[1] / terrain.cell, max[2]],
    )
}

/// An edit of a terrain's heights (#25), applied in the order written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Edit {
    /// Adds value noise mapped to `low..high` meters.
    Noise {
        noise: crate::noise::Noise,
        low: f32,
        high: f32,
    },
    /// Adds a smooth bump of `by` meters (negative to lower) within `radius` cells
    /// of `at`.
    Bump { at: [f32; 2], radius: f32, by: f32 },
    /// Sets every corner within `radius` cells of `at` to `to` meters.
    Flatten { at: [f32; 2], radius: f32, to: f32 },
    /// Sets the corner `at` to `to` meters.
    Set { at: [u32; 2], to: f32 },
}

/// The squared distance from the corner `(x, z)` to `at`, in cells, in `f64` so that
/// whole-cell distances are exact.
fn distance2(x: usize, z: usize, at: [f32; 2]) -> f64 {
    let dx = x as f64 - f64::from(at[0]);
    let dz = z as f64 - f64::from(at[1]);
    dx * dx + dz * dz
}

/// Applies `edit` to `heights`, the corners of a terrain `size` cells wide and deep,
/// `x` fastest.
pub(crate) fn apply(edit: &Edit, heights: &mut [f32], size: [u32; 2]) {
    let w = size[0] as usize + 1;
    let corners = heights
        .iter_mut()
        .enumerate()
        .map(|(i, h)| (i % w, i / w, h));
    match *edit {
        Edit::Noise { noise, low, high } => {
            for (x, z, h) in corners {
                *h += low + (high - low) * noise.value(x as u32, z as u32);
            }
        }
        Edit::Bump { at, radius, by } => {
            let r2 = f64::from(radius) * f64::from(radius);
            for (x, z, h) in corners {
                let d2 = distance2(x, z, at);
                if d2 < r2 {
                    // 1 at the center, 0 at the radius, flat at both: one minus the
                    // smoothstep of the distance.
                    let t = (d2.sqrt() / f64::from(radius)) as f32;
                    *h += by * (1.0 - t * t * (3.0 - 2.0 * t));
                }
            }
        }
        Edit::Flatten { at, radius, to } => {
            let r2 = f64::from(radius) * f64::from(radius);
            for (x, z, h) in corners {
                if distance2(x, z, at) <= r2 {
                    *h = to;
                }
            }
        }
        Edit::Set { at, to } => heights[at[1] as usize * w + at[0] as usize] = to,
    }
}
