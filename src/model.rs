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
use crate::terrain;
use crate::transform::Transform;
use crate::{Color, Error, ErrorCode, Limits, Result};

/// The most nodes in one glb: a model, and every part that uses a model, however
/// deeply nested.
pub(crate) const MAX_NODES: usize = 65536;

fn uses(doc: &Document, e: Entry) -> &[Use] {
    match e {
        Entry::Shapes(i) => &doc.shape_models[i].uses,
        Entry::Voxels(_) | Entry::Terrain(_) => &[],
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
    /// The meshes of the chunks of each `chunk=` terrain, with their chunks.
    chunks: HashMap<Entry, Vec<terrain::Chunk>>,
}

impl Built {
    /// The whole mesh of `e`: its own when it uses no model.
    pub(crate) fn whole(&self, e: Entry) -> &Mesh {
        self.whole.get(&e).unwrap_or_else(|| &self.own[&e])
    }

    pub(crate) fn own(&self, e: Entry) -> &Mesh {
        &self.own[&e]
    }

    /// The chunks of `e`, a `chunk=` terrain, if they were built.
    pub(crate) fn chunks(&self, e: Entry) -> Option<&[terrain::Chunk]> {
        self.chunks.get(&e).map(Vec::as_slice)
    }

    /// The whole mesh of `e`, taken out.
    pub(crate) fn take(mut self, e: Entry) -> Mesh {
        self.whole
            .remove(&e)
            .or_else(|| self.own.remove(&e))
            .unwrap_or_default()
    }
}

/// Meshes `roots` and every model they use, each once, with the whole meshes of the
/// models that use others when `whole`. `vertices` counts the vertices of every mesh
/// made, against [`Limits::max_vertices`]. With `chunks`, the chunks of `chunk=` terrains
/// are built too, and their vertices counted.
pub(crate) fn build(
    doc: &Document,
    roots: &[Entry],
    texture: Option<&PaletteTexture>,
    limits: &Limits,
    vertices: &mut u64,
    whole: bool,
    chunks: bool,
) -> Result<Built> {
    let mut built = Built::default();
    for e in postorder(doc, roots) {
        let own = match doc.source(e) {
            Source::Voxels(m) => mesher::mesh(m, &doc.palettes, texture, limits, vertices)?,
            Source::Shapes(m) => primitive::mesh(m, &doc.palettes, texture, limits, vertices)?,
            Source::Terrain(t) => terrain::mesh(t, texture, limits, vertices)?,
        };
        if let (true, Source::Terrain(t)) = (chunks, doc.source(e)) {
            if let Some(list) = terrain::chunks(t, texture, limits, vertices)? {
                built.chunks.insert(e, list);
            }
        }
        if let Source::Shapes(m) = doc.source(e) {
            if whole && !m.uses.is_empty() {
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
    // Reserved fallibly, so that a mesh past what this platform can hold is refused
    // rather than a panic.
    fn room<T>(count: u64, model: &ShapeModel) -> Result<Vec<T>> {
        let mut v = Vec::new();
        usize::try_from(count)
            .ok()
            .and_then(|n| v.try_reserve_exact(n).ok())
            .ok_or_else(|| {
                Error::new(
                    ErrorCode::LimitExceeded,
                    format!(
                        "Model `{}` meshes to more than this platform can hold",
                        model.name
                    ),
                )
            })?;
        Ok(v)
    }
    let mut mesh = Mesh {
        positions: room(count, model)?,
        normals: room(count, model)?,
        uvs: room(count, model)?,
        indices: room(triangles.saturating_mul(3), model)?,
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
                let corners = [base + t[0], base + b, base + c];
                // A triangle that a used model's scale collapses to a line or a point,
                // in `f32`, is left out.
                if primitive::collapsed(corners.map(|i| mesh.positions[i as usize])) {
                    continue;
                }
                mesh.indices.extend_from_slice(&corners);
            }
        }
        if !translucent {
            mesh.translucent_start = mesh.indices.len();
        }
    }
    // Scales nested deep enough leave `f32`: such a model is refused.
    if !mesh.positions.iter().flatten().all(|v| v.is_finite()) {
        return Err(Error::new(
            ErrorCode::LimitExceeded,
            format!(
                "Model `{}` is too large: the models it uses are scaled past what `f32` holds",
                model.name
            ),
        ));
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

/// What the glb trees of some models need of a document: each model they reach, with
/// its name, origin, unit and uses. Kept by an [`Export`](crate::Export) so that it
/// makes each tree only when it writes its glb.
#[derive(Clone, Debug, Default)]
pub(crate) struct Graph {
    models: HashMap<Entry, GraphModel>,
    /// The glb nodes each model makes, itself and the parts under it.
    count: HashMap<Entry, usize>,
}

#[derive(Clone, Debug)]
struct GraphModel {
    name: String,
    origin: [f32; 3],
    unit: f32,
    uses: Vec<Use>,
}

impl Graph {
    /// The graph of `roots` and the models they use. Fails when a root that uses
    /// models would make more than [`MAX_NODES`] nodes.
    pub(crate) fn new(doc: &Document, roots: &[Entry]) -> Result<Graph> {
        let mut models = HashMap::new();
        // The nodes under each model, counted before any is made.
        let mut count: HashMap<Entry, usize> = HashMap::new();
        for e in postorder(doc, roots) {
            let n = uses(doc, e)
                .iter()
                .fold(1usize, |sum, u| sum.saturating_add(count[&u.model]));
            count.insert(e, n);
            let (origin, unit) = match doc.source(e) {
                Source::Voxels(m) => (m.origin, m.unit),
                Source::Shapes(m) => (m.origin, m.unit),
                Source::Terrain(t) => (t.origin(), t.cell),
            };
            models.insert(
                e,
                GraphModel {
                    name: doc.source(e).name().to_owned(),
                    origin,
                    unit,
                    uses: uses(doc, e).to_vec(),
                },
            );
        }
        for root in roots {
            if count[root] > MAX_NODES {
                return Err(Error::new(
                    ErrorCode::LimitExceeded,
                    format!(
                        "Model `{}` makes more glb nodes than the limit of {MAX_NODES}",
                        doc.source(*root).name()
                    ),
                ));
            }
        }
        Ok(Graph { models, count })
    }

    /// The nodes of `root`'s glb tree: 0 for a model that uses no other.
    pub(crate) fn node_count(&self, root: Entry) -> usize {
        match self.models.get(&root) {
            Some(m) if !m.uses.is_empty() => self.count.get(&root).copied().unwrap_or(0),
            _ => 0,
        }
    }

    fn postorder(&self, root: Entry) -> Vec<Entry> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        seen.insert(root);
        let mut stack = vec![(root, 0usize)];
        while let Some(top) = stack.last_mut() {
            let (e, i) = *top;
            let list = &self.models[&e].uses;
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
        out
    }
}

/// The glb tree of `root`, or `None` when it uses no model. `graph` holds `root`,
/// whose nodes it has counted.
pub(crate) fn tree(graph: &Graph, root: Entry) -> Option<Tree> {
    if graph.models[&root].uses.is_empty() {
        return None;
    }
    let mut order = graph.postorder(root);
    // The model's mesh first, then those of the models it uses.
    order.rotate_right(1);
    let part_of: HashMap<Entry, usize> = order.iter().enumerate().map(|(i, &e)| (e, i)).collect();
    let parts = order
        .iter()
        .map(|&e| (graph.models[&e].name.clone(), e))
        .collect();
    let mut nodes = vec![TreeNode {
        name: graph.models[&root].name.clone(),
        part: part_of[&root],
        matrix: None,
        children: Vec::new(),
    }];
    let mut stack = vec![(0usize, root)];
    while let Some((n, e)) = stack.pop() {
        let model = &graph.models[&e];
        for u in &model.uses {
            let index = nodes.len();
            nodes.push(TreeNode {
                name: u.name.clone(),
                part: part_of[&u.model],
                matrix: Some(
                    u.transform
                        .gltf_matrix([0, 1, 2].map(|i| (u.at[i] - model.origin[i]) * model.unit)),
                ),
                children: Vec::new(),
            });
            nodes[n].children.push(index);
            stack.push((index, u.model));
        }
    }
    Some(Tree { parts, nodes })
}

/// A triangle in a model's units, with its unit normal and its color, unlit.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tri {
    pub corners: [[f32; 3]; 3],
    pub normal: [f32; 3],
    pub color: Color,
}

/// The triangles of the model of primitives `root`, the models it uses included, in
/// its units: opaque, then translucent. `None` once there would be more than `max`,
/// counted before any model's triangles are moved into another's, or once a point
/// is not finite.
pub(crate) fn triangles(doc: &Document, root: Entry, max: u64) -> Option<(Vec<Tri>, Vec<Tri>)> {
    let order = postorder(doc, &[root]);
    // The count of each model's whole, before any triangle is kept: each model's own
    // are made, counted and dropped, then made again when they are moved.
    let mut whole: HashMap<Entry, u64> = HashMap::new();
    // How many parts use each model, to drop its triangles after the last.
    let mut users: HashMap<Entry, usize> = HashMap::new();
    for &e in &order {
        let mut count = own_triangles(doc, e, max).map(|(o, c)| (o.len() + c.len()) as u64)?;
        for u in uses(doc, e) {
            count = count.saturating_add(whole[&u.model]);
            *users.entry(u.model).or_default() += 1;
        }
        if count > max {
            return None;
        }
        whole.insert(e, count);
    }
    let mut memo: HashMap<Entry, (Vec<Tri>, Vec<Tri>)> = HashMap::new();
    for e in order {
        let (mut opaque, mut clear) = own_triangles(doc, e, max)?;
        if let Source::Shapes(m) = doc.source(e) {
            for u in &m.uses {
                let (origin, unit) = placement(doc, u.model);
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
                let (co, cc) = &memo[&u.model];
                // A triangle a scale collapses is left out, as in the mesh.
                let kept = |t: &Tri| !primitive::collapsed(t.corners);
                opaque.extend(co.iter().map(moved).filter(kept));
                clear.extend(cc.iter().map(moved).filter(kept));
                let left = users.get_mut(&u.model)?;
                *left -= 1;
                if *left == 0 {
                    memo.remove(&u.model);
                }
            }
            let finite = |t: &Tri| t.corners.iter().flatten().all(|v| v.is_finite());
            if !opaque.iter().chain(&clear).all(finite) {
                return None;
            }
        }
        memo.insert(e, (opaque, clear));
    }
    memo.remove(&root)
}

/// The triangles of model `e` alone, in its units: opaque, then translucent.
fn own_triangles(doc: &Document, e: Entry, max: u64) -> Option<(Vec<Tri>, Vec<Tri>)> {
    Some(match doc.source(e) {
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
            (lit(o), lit(c))
        }
        Source::Terrain(t) => terrain::triangles(t, max)?,
    })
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

/// A model's origin in its units, and its unit in meters: a point `q` of its
/// triangles is `(q - origin) * unit` meters from where it stands.
pub(crate) fn placement(doc: &Document, e: Entry) -> ([f32; 3], f32) {
    match doc.source(e) {
        Source::Voxels(v) => (v.origin, v.unit),
        Source::Shapes(s) => (s.origin, s.unit),
        Source::Terrain(t) => (t.origin(), t.cell),
    }
}
