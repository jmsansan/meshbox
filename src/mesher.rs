//! Greedy meshing of voxel models.
//!
//! Faces between two solid voxels are dropped; the faces of one key and direction in
//! one plane are merged into rectangles, each two triangles with one flat color. The
//! output depends only on the model: rectangles come in a fixed order (axis, then
//! direction, then plane, then row), and positions are computed with exactly rounded
//! `f32` operations, so the same text gives the same bytes on every platform.
//!
//! Greedy meshing is fast, not optimal: some shapes take a rectangle or two more than
//! the fewest possible. Where a large rectangle meets two small ones, their shared
//! edge has a T-junction; every corner sits exactly on whole voxels, so the surface
//! has no cracks, and each unit length of edge is used once in each direction.
//!
//! With `ao=on` (#36) each face's corners get the classic voxel ambient occlusion:
//! of the three voxels outside the face that touch a corner (the two sides and the
//! diagonal), opaque ones darken it, from 3 (open) down to 0 (both sides, a corner
//! in a crease). Only faces with equal corners merge, and only along a direction in
//! which the occlusion does not change, so a rectangle's four corners are exactly its
//! faces' corners. Its two triangles meet on the darker diagonal (the smaller sum of
//! occlusion levels; the first diagonal on a tie), which keeps a dark corner's shade
//! square instead of drawn out along the diagonal.

use crate::mesh::Mesh;
use crate::palette::{Palette, PaletteTexture};
use crate::voxel::VoxelModel;
use crate::{Error, ErrorCode, Limits, Result};

/// A rectangle of faces in voxel units: its corners, counter-clockwise seen from
/// outside, its normal axis and sign, its palette key index (from 1), and the
/// ambient occlusion level of each corner, 0 to 3 (3, open, without `ao=on`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Quad {
    pub corners: [[i32; 3]; 4],
    pub axis: usize,
    pub positive: bool,
    pub cell: u16,
    pub ao: [u8; 4],
}

impl Quad {
    /// The quad's two triangles, as indices of its corners: split on the darker
    /// diagonal.
    pub(crate) fn triangles(&self) -> [[usize; 3]; 2] {
        split(self.ao)
    }
}

/// Two triangles of a quad whose corners have occlusion `ao`: along corners 0 and 2
/// unless corners 1 and 3 are darker together.
pub(crate) fn split(ao: [u8; 4]) -> [[usize; 3]; 2] {
    if ao[0] + ao[2] > ao[1] + ao[3] {
        [[1, 2, 3], [1, 3, 0]]
    } else {
        [[0, 1, 2], [0, 2, 3]]
    }
}

/// The occlusion level, 0 to 3, of a corner whose two side neighbors and diagonal
/// neighbor are opaque or not.
pub(crate) fn corner_level(side1: bool, side2: bool, diagonal: bool) -> u8 {
    if side1 && side2 {
        0
    } else {
        3 - side1 as u8 - side2 as u8 - diagonal as u8
    }
}

/// An occlusion level as `Mesh::ao` has it, 0 to 1.
pub(crate) fn ao_value(level: u8) -> f32 {
    [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0][level.min(3) as usize]
}

/// The rectangles of a model's surface, opaque first, and the number of single faces
/// they cover.
/// Stops with `None` once there are more than `max` rectangles, so that a model past
/// the triangle limit costs no more memory than the limit allows.
pub(crate) fn quads(
    model: &VoxelModel,
    palette: &Palette,
    max: u64,
) -> Option<(Vec<Quad>, Vec<Quad>, u64)> {
    let translucent: Vec<bool> = std::iter::once(false)
        .chain(palette.keys.iter().map(|(_, c)| !c.is_opaque()))
        .collect();
    let [w, d, h] = model.size;
    // Sizes along X, Y and Z.
    let dims = [w as i32, h as i32, d as i32];
    // The step in `cells` along X, Y and Z.
    let stride = [1, w as usize * d as usize, w as usize];
    // Whether the face of a voxel of `cell` against a neighbor of `other` shows.
    let visible = |cell: u16, other: u16| -> bool {
        if cell == 0 {
            return false;
        }
        if other == 0 {
            return true;
        }
        match (translucent[cell as usize], translucent[other as usize]) {
            (false, false) => false,
            (false, true) => true,
            (true, false) => false,
            (true, true) => cell != other,
        }
    };
    // Rarely more rectangles than solid voxels; reserving that avoids most growth.
    let solid = model.cells.iter().filter(|&&c| c != 0).count();
    // Capped, so that a large solid model that merges into few rectangles does not
    // reserve memory for one per voxel.
    let reserve = (solid as u64).min(max).min(1 << 16) as usize;
    let (mut opaque, mut clear) = (Vec::with_capacity(reserve), Vec::new());
    let mut faces = 0u64;
    for axis in 0..3 {
        // The plane's two other axes, so that u × v points along +axis.
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let (nu, nv) = (dims[u] as usize, dims[v] as usize);
        // Each shown face's key, and its corners' occlusion levels above it, two bits
        // a corner in the order (0, 0), (1, 0), (1, 1), (0, 1) along u and v.
        let mut mask = vec![0u32; nu * nv];
        for positive in [false, true] {
            for layer in 0..dims[axis] {
                let mut any = false;
                // The neighbor is outside the model on the last layer of this side.
                let edge = if positive {
                    layer + 1 == dims[axis]
                } else {
                    layer == 0
                };
                for j in 0..nv {
                    let row = layer as usize * stride[axis] + j * stride[v];
                    for i in 0..nu {
                        let index = row + i * stride[u];
                        let cell = model.cells[index];
                        let shown = cell != 0
                            && (edge || {
                                let other = if positive {
                                    model.cells[index + stride[axis]]
                                } else {
                                    model.cells[index - stride[axis]]
                                };
                                visible(cell, other)
                            });
                        mask[j * nu + i] = if !shown {
                            0
                        } else if model.ao && !edge {
                            let layer_out = if positive { layer + 1 } else { layer - 1 };
                            let solid = |du: i64, dv: i64| -> bool {
                                let (a, b) = (i as i64 + du, j as i64 + dv);
                                if a < 0 || b < 0 || a >= nu as i64 || b >= nv as i64 {
                                    return false;
                                }
                                let c = model.cells[layer_out as usize * stride[axis]
                                    + b as usize * stride[v]
                                    + a as usize * stride[u]];
                                c != 0 && !translucent[c as usize]
                            };
                            let mut pack = 0u32;
                            for (k, (su, sv)) in
                                [(-1, -1), (1, -1), (1, 1), (-1, 1)].into_iter().enumerate()
                            {
                                let level = corner_level(solid(su, 0), solid(0, sv), solid(su, sv));
                                pack |= u32::from(level) << (2 * k);
                            }
                            u32::from(cell) | pack << 16
                        } else {
                            u32::from(cell) | 0xff << 16
                        };
                        if shown {
                            any = true;
                            faces += 1;
                        }
                    }
                }
                if !any {
                    continue;
                }
                let plane = if positive { layer + 1 } else { layer };
                // Greedy: from each unvisited face, grow along u, then along v while
                // the whole row matches.
                for j in 0..nv {
                    let mut i = 0;
                    while i < nu {
                        let face = mask[j * nu + i];
                        if face == 0 {
                            i += 1;
                            continue;
                        }
                        let pack = face >> 16;
                        let level = |k: u32| ((pack >> (2 * k)) & 3) as u8;
                        let ao = [level(0), level(1), level(2), level(3)];
                        // Merging along u keeps the corners only if they do not change
                        // along u, and likewise along v.
                        let along_u = ao[0] == ao[1] && ao[3] == ao[2];
                        let along_v = ao[0] == ao[3] && ao[1] == ao[2];
                        let mut width = 1;
                        while along_u && i + width < nu && mask[j * nu + i + width] == face {
                            width += 1;
                        }
                        let mut height = 1;
                        'grow: while along_v && j + height < nv {
                            for k in 0..width {
                                if mask[(j + height) * nu + i + k] != face {
                                    break 'grow;
                                }
                            }
                            height += 1;
                        }
                        let cell = face as u16;
                        for row in j..j + height {
                            mask[row * nu + i..row * nu + i + width].fill(0);
                        }
                        let corner = |du: usize, dv: usize| {
                            let mut c = [0i32; 3];
                            c[axis] = plane;
                            c[u] = (i + du) as i32;
                            c[v] = (j + dv) as i32;
                            c
                        };
                        let mut corners = [
                            corner(0, 0),
                            corner(width, 0),
                            corner(width, height),
                            corner(0, height),
                        ];
                        let mut ao = ao;
                        if !positive {
                            corners = [corners[0], corners[3], corners[2], corners[1]];
                            ao = [ao[0], ao[3], ao[2], ao[1]];
                        }
                        let quad = Quad {
                            corners,
                            axis,
                            positive,
                            cell,
                            ao,
                        };
                        if (opaque.len() + clear.len()) as u64 >= max {
                            return None;
                        }
                        // Growth that the platform cannot allocate ends meshing as a
                        // limit, never a panic.
                        let list = if translucent[cell as usize] {
                            &mut clear
                        } else {
                            &mut opaque
                        };
                        if list.try_reserve(1).is_err() {
                            return None;
                        }
                        if translucent[cell as usize] {
                            clear.push(quad);
                        } else {
                            opaque.push(quad);
                        }
                        i += width;
                    }
                }
            }
        }
    }
    Some((opaque, clear, faces))
}

/// The mesh of `model`, whose palette is `palettes[model.palette]`, with UVs into
/// `texture`. `vertices` counts the vertices of the document's meshes so far.
pub(crate) fn mesh(
    model: &VoxelModel,
    palettes: &[Palette],
    texture: Option<&PaletteTexture>,
    limits: &Limits,
    vertices: &mut u64,
) -> Result<Mesh> {
    let palette = &palettes[model.palette];
    let Some((opaque, clear, faces)) = quads(model, palette, limits.max_triangles / 2) else {
        return Err(Error::new(
            ErrorCode::LimitExceeded,
            format!(
                "Model `{}` meshes to more triangles than the limit of {}",
                model.name, limits.max_triangles
            ),
        ));
    };
    let count = (opaque.len() + clear.len()) as u64;
    *vertices += count * 4;
    if *vertices > limits.max_vertices {
        return Err(Error::new(
            ErrorCode::LimitExceeded,
            format!(
                "With model `{}`, the meshes have more vertices than the limit of {}",
                model.name, limits.max_vertices
            ),
        ));
    }
    let n = count as usize;
    let mut mesh = Mesh {
        positions: Vec::with_capacity(n * 4),
        normals: Vec::with_capacity(n * 4),
        uvs: Vec::with_capacity(n * 4),
        indices: Vec::with_capacity(n * 6),
        translucent_start: opaque.len() * 6,
        naive_triangles: faces * 2,
        water: 0,
        ao: Vec::new(),
        wind: Vec::new(),
    };
    if model.ao {
        mesh.ao.reserve_exact(n * 4);
    }
    // The wind (#36): each vertex of a swaying key's faces weighs from 0 at the
    // bottom of those keys' voxels to the weight at their top, linearly in height.
    let wind = model.wind.as_ref().and_then(|w| {
        let sways = |cell: u16| cell != 0 && w.keys.contains(&model.keys[cell as usize - 1]);
        let [width, depth, _] = model.size;
        let layer = (width * depth) as usize;
        let mut rows = model
            .cells
            .chunks(layer.max(1))
            .enumerate()
            .filter(|(_, r)| r.iter().any(|&c| sways(c)));
        let low = rows.next()?.0;
        let high = rows.next_back().map_or(low, |(y, _)| y) + 1;
        Some((w.weight, low as f32, high as f32, sways))
    });
    if wind.is_some() {
        mesh.wind.reserve_exact(n * 4);
    }
    // Each key's UV, looked up once.
    let uvs: Vec<[f32; 2]> = model
        .keys
        .iter()
        .map(|&key| {
            texture
                .and_then(|t| t.uv_of(model.palette, key))
                .unwrap_or([0.0, 0.0])
        })
        .collect();
    for quad in opaque.iter().chain(&clear) {
        let uv = uvs[quad.cell as usize - 1];
        let mut normal = [0.0f32; 3];
        normal[quad.axis] = if quad.positive { 1.0 } else { -1.0 };
        let base = mesh.positions.len() as u32;
        for (k, c) in quad.corners.into_iter().enumerate() {
            mesh.positions.push(position(c, model.origin, model.unit));
            mesh.normals.push(normal);
            mesh.uvs.push(uv);
            if model.ao {
                mesh.ao.push(ao_value(quad.ao[k]));
            }
            if let Some((weight, low, high, sways)) = &wind {
                mesh.wind.push(if sways(quad.cell) {
                    weight * (c[1] as f32 - low) / (high - low)
                } else {
                    0.0
                });
            }
        }
        for t in quad.triangles() {
            mesh.indices.extend(t.map(|k| base + k as u32));
        }
    }
    Ok(mesh)
}

/// A corner in voxel units to meters from the origin.
pub(crate) fn position(c: [i32; 3], origin: [f32; 3], unit: f32) -> [f32; 3] {
    [
        (c[0] as f32 - origin[0]) * unit,
        (c[1] as f32 - origin[1]) * unit,
        (c[2] as f32 - origin[2]) * unit,
    ]
}

#[cfg(test)]
mod ao_tests {
    use super::{ao_value, corner_level, split};

    #[test]
    fn corner_levels() {
        assert_eq!(corner_level(false, false, false), 3);
        assert_eq!(corner_level(false, false, true), 2);
        assert_eq!(corner_level(true, false, false), 2);
        assert_eq!(corner_level(true, false, true), 1);
        assert_eq!(corner_level(false, true, true), 1);
        // Both sides: a crease, whatever the diagonal.
        assert_eq!(corner_level(true, true, false), 0);
        assert_eq!(corner_level(true, true, true), 0);
        assert_eq!(ao_value(0), 0.0);
        assert_eq!(ao_value(3), 1.0);
    }

    #[test]
    fn quads_split_on_the_darker_diagonal() {
        let default = [[0, 1, 2], [0, 2, 3]];
        let flipped = [[1, 2, 3], [1, 3, 0]];
        assert_eq!(split([3, 3, 3, 3]), default);
        assert_eq!(split([0, 3, 3, 3]), default);
        assert_eq!(split([3, 0, 3, 3]), flipped);
        assert_eq!(split([3, 3, 3, 0]), flipped);
        // A tie keeps the first diagonal.
        assert_eq!(split([1, 2, 1, 2]), default);
        assert_eq!(split([2, 1, 2, 1]), flipped);
    }
}
