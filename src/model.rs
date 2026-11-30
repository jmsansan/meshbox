//! Composed models (#19): models of primitives whose parts use other models.
//!
//! A model's whole mesh is its own shapes' mesh with the whole meshes of the models it
//! uses merged in, each moved where its part puts it. In a glb, a used model is a
//! child node instead, with its own matrix, sharing that model's own mesh. Every walk
//! here is iterative and visits each model once, so that deep or wide nesting costs
//! no stack and no repeated work.

use std::collections::{HashMap, HashSet};

use crate::document::{Document, Entry, Source};
use crate::mesh::Mesh;
use crate::mesher;
use crate::palette::PaletteTexture;
use crate::primitive::{self, ShapeModel, Use};
use crate::transform::Transform;
use crate::{Color, Error, ErrorCode, Limits, Result};

/// The most nodes in one glb: a model, and every part that uses a model, however
/// deeply nested.
pub(crate) const MAX_NODES: usize = 65536;

fn uses(doc: &Document, e: Entry) -> &[Use] {
    match e {
        Entry::Shapes(i) => &doc.shape_models[i].uses,
        Entry::Voxels(_) => &[],
    }
}

/// The models that `roots` use, directly or not, and `roots`: each after the models
/// it uses, each once.
pub(crate) fn postorder(doc: &Document, roots: &[Entry]) -> Vec<Entry> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for &root in roots {
        if !seen.insert(root) {
            continue;
        }
        let mut stack = vec![(root, 0usize)];
        while let Some(top) = stack.last_mut() {
            let (e, i) = *top;
            let list = uses(doc, e);
            if i < list.len() {
                top.1 += 1;
                let child = list[i].model;
                if seen.insert(child) {
                    stack.push((child, 0));
                }
            } else {
                out.push(e);
                stack.pop();
            }
        }
    }
    out
}

/// A mesh to merge, and where its points go when it is not the model's own.
type Piece<'m> = (&'m Mesh, Option<([f32; 3], &'m Transform)>);

/// Where the origin of the model that `u` uses goes, in meters from `model`'s origin.
fn offset(model: &ShapeModel, u: &Use) -> [f32; 3] {
    [0, 1, 2].map(|i| (u.at[i] - model.origin[i]) * model.unit)
}

/// The meshes of the models reached from some roots.
#[derive(Clone, Debug, Default)]
pub(crate) struct Built {
    /// Each model's own mesh: its voxels, or its shapes without the models it uses.
    own: HashMap<Entry, Mesh>,
    /// The whole mesh of each model that uses others.
    whole: HashMap<Entry, Mesh>,
}

impl Built {
    /// The whole mesh of `e`: its own when it uses no model.
    pub(crate) fn whole(&self, e: Entry) -> &Mesh {
        self.whole.get(&e).unwrap_or_else(|| &self.own[&e])
    }

    pub(crate) fn own(&self, e: Entry) -> &Mesh {
        &self.own[&e]
    }

    /// The whole mesh of `e`, taken out.
    pub(crate) fn take(mut self, e: Entry) -> Mesh {
        self.whole
            .remove(&e)
            .or_else(|| self.own.remove(&e))
            .unwrap_or_default()
    }
}

/// Meshes `roots` and every model they use, each once. `vertices` counts the vertices
/// of every mesh made, against [`Limits::max_vertices`].
pub(crate) fn build(
    doc: &Document,
    roots: &[Entry],
    texture: Option<&PaletteTexture>,
    limits: &Limits,
    vertices: &mut u64,
) -> Result<Built> {
    let mut built = Built::default();
    for e in postorder(doc, roots) {
        let own = match doc.source(e) {
            Source::Voxels(m) => mesher::mesh(m, &doc.palettes, texture, limits, vertices)?,
            Source::Shapes(m) => primitive::mesh(m, &doc.palettes, texture, limits, vertices)?,
        };
        if let Source::Shapes(m) = doc.source(e) {
            if !m.uses.is_empty() {
                let whole = merge(m, &own, &built, limits, vertices)?;
                built.whole.insert(e, whole);
            }
        }
        built.own.insert(e, own);
    }
    Ok(built)
}

/// `model`'s own mesh with the whole meshes of the models it uses, opaque triangles
/// first, each piece in part order.
fn merge(
    model: &ShapeModel,
    own: &Mesh,
    built: &Built,
    limits: &Limits,
    vertices: &mut u64,
) -> Result<Mesh> {
    let pieces: Vec<Piece> = std::iter::once((own, None))
        .chain(
            model
                .uses
                .iter()
                .map(|u| (built.whole(u.model), Some((offset(model, u), &u.transform)))),
        )
        .collect();
    let triangles: u64 = pieces.iter().map(|(m, _)| m.indices.len() as u64 / 3).sum();
    if triangles > limits.max_triangles {
        return Err(Error::new(
            ErrorCode::LimitExceeded,
            format!(
                "Model `{}` meshes to more triangles than the limit of {}",
                model.name, limits.max_triangles
            ),
        ));
    }
    let count: u64 = pieces.iter().map(|(m, _)| m.positions.len() as u64).sum();
    *vertices += count;
    if *vertices > limits.max_vertices {
        return Err(Error::new(
            ErrorCode::LimitExceeded,
            format!(
                "With model `{}`, the meshes have more vertices than the limit of {}",
                model.name, limits.max_vertices
            ),
        ));
    }
    let mut mesh = Mesh {
        positions: Vec::with_capacity(count as usize),
        normals: Vec::with_capacity(count as usize),
        uvs: Vec::with_capacity(count as usize),
        indices: Vec::with_capacity(triangles as usize * 3),
        ..Mesh::default()
    };
    let mut bases = Vec::with_capacity(pieces.len());
    for (m, place) in &pieces {
        bases.push(mesh.positions.len() as u32);
        match place {
            None => {
                mesh.positions.extend_from_slice(&m.positions);
                mesh.normals.extend_from_slice(&m.normals);
            }
            Some((offset, t)) => {
                mesh.positions.extend(m.positions.iter().map(|&p| {
                    let v = t.apply(p);
                    [offset[0] + v[0], offset[1] + v[1], offset[2] + v[2]]
                }));
                mesh.normals
                    .extend(m.normals.iter().map(|&n| t.apply_normal(n)));
            }
        }
        mesh.uvs.extend_from_slice(&m.uvs);
        mesh.naive_triangles += m.naive_triangles;
    }
    for translucent in [false, true] {
        for ((m, place), &base) in pieces.iter().zip(&bases) {
            let indices = if translucent {
                m.translucent_indices()
            } else {
                m.opaque_indices()
            };
            let flip = place.is_some_and(|(_, t)| t.flip);
            for t in indices.chunks(3) {
                let (b, c) = if flip { (t[2], t[1]) } else { (t[1], t[2]) };
                mesh.indices
                    .extend_from_slice(&[base + t[0], base + b, base + c]);
            }
        }
        if !translucent {
            mesh.translucent_start = mesh.indices.len();
        }
    }
    Ok(mesh)
}

/// A glb's nodes for one model: the models whose own meshes it writes, and its tree,
/// the model's node first.
#[derive(Clone, Debug)]
pub(crate) struct Tree {
    pub parts: Vec<(String, Entry)>,
    pub nodes: Vec<TreeNode>,
}

/// A node of a [`Tree`]: its name, the index of its model among the tree's parts, its
/// matrix, and its children's indices.
#[derive(Clone, Debug)]
pub(crate) struct TreeNode {
    pub name: String,
    pub part: usize,
    pub matrix: Option<[f32; 16]>,
    pub children: Vec<usize>,
}

/// The glb tree of `root`, or `None` when it uses no model.
pub(crate) fn tree(doc: &Document, root: Entry) -> Result<Option<Tree>> {
    if uses(doc, root).is_empty() {
        return Ok(None);
    }
    let mut order = postorder(doc, &[root]);
    // The nodes under each model, counted before any is made.
    let mut count: HashMap<Entry, usize> = HashMap::new();
    for &e in &order {
        let n = uses(doc, e)
            .iter()
            .fold(1usize, |sum, u| sum.saturating_add(count[&u.model]));
        count.insert(e, n);
    }
    // The model's mesh first, then those of the models it uses.
    order.rotate_right(1);
    let part_of: HashMap<Entry, usize> = order.iter().enumerate().map(|(i, &e)| (e, i)).collect();
    let parts = order
        .iter()
        .map(|&e| (doc.source(e).name().to_owned(), e))
        .collect();
    if count[&root] > MAX_NODES {
        return Err(Error::new(
            ErrorCode::LimitExceeded,
            format!(
                "Model `{}` makes more glb nodes than the limit of {MAX_NODES}",
                doc.source(root).name()
            ),
        ));
    }
    let mut nodes = vec![TreeNode {
        name: doc.source(root).name().to_owned(),
        part: part_of[&root],
        matrix: None,
        children: Vec::new(),
    }];
    let mut stack = vec![(0usize, root)];
    while let Some((n, e)) = stack.pop() {
        let Source::Shapes(model) = doc.source(e) else {
            continue;
        };
        for u in &model.uses {
            let index = nodes.len();
            nodes.push(TreeNode {
                name: u.name.clone(),
                part: part_of[&u.model],
                matrix: Some(u.transform.gltf_matrix(offset(model, u))),
                children: Vec::new(),
            });
            nodes[n].children.push(index);
            stack.push((index, u.model));
        }
    }
    Ok(Some(Tree { parts, nodes }))
}

/// A triangle in a model's units, with its unit normal and its color, unlit.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tri {
    pub corners: [[f32; 3]; 3],
    pub normal: [f32; 3],
    pub color: Color,
}

/// The triangles of the model of primitives `root`, the models it uses included, in
/// its units: opaque, then translucent. `None` once there would be more than `max`.
pub(crate) fn triangles(doc: &Document, root: Entry, max: u64) -> Option<(Vec<Tri>, Vec<Tri>)> {
    let mut memo: HashMap<Entry, (Vec<Tri>, Vec<Tri>)> = HashMap::new();
    for e in postorder(doc, &[root]) {
        let tris = match doc.source(e) {
            Source::Voxels(m) => {
                let palette = &doc.palettes[m.palette];
                let (opaque, clear, _) = mesher::quads(m, palette, max / 2)?;
                let side = |quads: Vec<mesher::Quad>| -> Vec<Tri> {
                    let mut out = Vec::with_capacity(quads.len() * 2);
                    for q in quads {
                        let color = palette
                            .keys
                            .get(q.cell as usize - 1)
                            .map_or(Color::TRANSPARENT, |&(_, c)| c);
                        let mut normal = [0.0; 3];
                        normal[q.axis] = if q.positive { 1.0 } else { -1.0 };
                        let v = q.corners.map(|c| c.map(|v| v as f32));
                        for corners in [[v[0], v[1], v[2]], [v[0], v[2], v[3]]] {
                            out.push(Tri {
                                corners,
                                normal,
                                color,
                            });
                        }
                    }
                    out
                };
                (side(opaque), side(clear))
            }
            Source::Shapes(m) => {
                let palette = &doc.palettes[m.palette];
                let (o, c) = primitive::triangles(m, palette, max)?;
                let lit = |list: Vec<primitive::Triangle>| -> Vec<Tri> {
                    list.into_iter()
                        .map(|t| {
                            let key = m.keys[t.key as usize];
                            let color = palette
                                .keys
                                .iter()
                                .find(|(k, _)| *k == key)
                                .map_or(Color::TRANSPARENT, |&(_, c)| c);
                            Tri {
                                corners: t.corners,
                                normal: t.normal,
                                color,
                            }
                        })
                        .collect()
                };
                let (mut opaque, mut clear) = (lit(o), lit(c));
                for u in &m.uses {
                    let (co, cc) = &memo[&u.model];
                    let total = (opaque.len() + clear.len() + co.len() + cc.len()) as u64;
                    if total > max {
                        return None;
                    }
                    let used = doc.source(u.model);
                    let (origin, unit) = match used {
                        Source::Voxels(v) => (v.origin, v.unit),
                        Source::Shapes(s) => (s.origin, s.unit),
                    };
                    let k = unit / m.unit;
                    let moved = |t: &Tri| {
                        let corners = t.corners.map(|q| {
                            let local = [0, 1, 2].map(|i| (q[i] - origin[i]) * k);
                            let v = u.transform.apply(local);
                            [u.at[0] + v[0], u.at[1] + v[1], u.at[2] + v[2]]
                        });
                        let corners = if u.transform.flip {
                            [corners[0], corners[2], corners[1]]
                        } else {
                            corners
                        };
                        Tri {
                            corners,
                            normal: u.transform.apply_normal(t.normal),
                            color: t.color,
                        }
                    };
                    opaque.extend(co.iter().map(moved));
                    clear.extend(cc.iter().map(moved));
                }
                (opaque, clear)
            }
        };
        memo.insert(e, tris);
    }
    memo.remove(&root)
}

/// The box, in `model`'s units, around the model `u` uses, whose box in its own units
/// is `inner`, with its origin and unit.
pub(crate) fn use_bounds(
    model_unit: f32,
    u: &Use,
    inner: ([f32; 3], [f32; 3]),
    origin: [f32; 3],
    unit: f32,
) -> ([f32; 3], [f32; 3]) {
    let k = unit / model_unit;
    primitive::mapped_box(inner.0, inner.1, |q| {
        let local = [0, 1, 2].map(|i| (q[i] - origin[i]) * k);
        let v = u.transform.apply(local);
        [u.at[0] + v[0], u.at[1] + v[1], u.at[2] + v[2]]
    })
}
