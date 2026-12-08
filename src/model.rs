//! Composed models (#19): models of primitives whose parts use other models.
//!
//! A model's whole mesh is its own shapes' mesh with the whole meshes of the models it
//! uses merged in, each moved where its part puts it. In a glb, a used model is a
//! child node instead, with its own matrix, sharing that model's own mesh. Every walk
//! here is iterative and visits each model once, so that deep or wide nesting costs
//! no stack and no repeated work.

use std::collections::{HashMap, HashSet};

use crate::document::{Document, Entry, Source};
use crate::material::Look;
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
    /// The own mesh of each model with pivoted shape parts, without them (#38).
    rest: HashMap<Entry, Mesh>,
    /// The mesh of each pivoted shape part, by model and index in its pivots, around
    /// its pivot.
    pieces: HashMap<(Entry, usize), Mesh>,
}

impl Built {
    /// The whole mesh of `e`: its own when it uses no model.
    pub(crate) fn whole(&self, e: Entry) -> &Mesh {
        self.whole.get(&e).unwrap_or_else(|| &self.own[&e])
    }

    /// What the glb node of `e` draws: its own mesh, its pivoted parts aside.
    pub(crate) fn node_mesh(&self, e: Entry) -> &Mesh {
        self.rest.get(&e).unwrap_or_else(|| &self.own[&e])
    }

    /// The mesh of the pivoted shape part `i` of `e`, around its pivot.
    pub(crate) fn piece(&self, e: Entry, i: usize) -> &Mesh {
        &self.pieces[&(e, i)]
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
/// made, against [`Limits::max_vertices`]. With `chunks`, for a glb export, the chunks
/// of `chunk=` terrains and the meshes of pivoted shape parts (with the rest of their
/// model's own mesh) are built too, and their vertices counted.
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
            if chunks && !m.pivots.is_empty() {
                let pivoted: Vec<usize> = m.pivots.iter().map(|p| p.shape).collect();
                let rest = ShapeModel {
                    shapes: (0..m.shapes.len())
                        .filter(|i| !pivoted.contains(i))
                        .map(|i| m.shapes[i].clone())
                        .collect(),
                    uses: Vec::new(),
                    pivots: Vec::new(),
                    ..m.clone()
                };
                let mesh = primitive::mesh(&rest, &doc.palettes, texture, limits, vertices)?;
                built.rest.insert(e, mesh);
                for (i, p) in m.pivots.iter().enumerate() {
                    let piece = ShapeModel {
                        shapes: vec![m.shapes[p.shape].clone()],
                        uses: Vec::new(),
                        pivots: Vec::new(),
                        origin: p.point,
                        ..m.clone()
                    };
                    let mesh = primitive::mesh(&piece, &doc.palettes, texture, limits, vertices)?;
                    built.pieces.insert((e, i), mesh);
                }
            }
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
        let before = mesh.positions.len();
        mesh.extend_attributes(m, before, m.positions.len());
        bases.push(before as u32);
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

/// A glb's nodes for one model: the meshes it writes, and its tree, the model's node
/// first.
#[derive(Clone, Debug)]
pub(crate) struct Tree {
    pub parts: Vec<(String, Entry, MeshPart)>,
    pub nodes: Vec<TreeNode>,
}

/// Which mesh of a model a part of a [`Tree`] writes.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum MeshPart {
    /// The model's own mesh, its pivoted shape parts aside.
    Own,
    /// Its pivoted shape part of that index, around its pivot.
    Pivoted(usize),
    /// Nothing: the node of a pivot for a part that uses a model.
    Empty,
}

/// A node of a [`Tree`]: its name, the index of its mesh among the tree's parts, where
/// it sits in its parent (a matrix, or for a pivot only a translation, so that it can
/// be animated), its parent's and children's indices, and its pivot in the units of
/// the model whose part it is.
#[derive(Clone, Debug)]
pub(crate) struct TreeNode {
    pub name: String,
    pub part: usize,
    pub matrix: Option<[f32; 16]>,
    pub translation: Option<[f32; 3]>,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub pivot: Option<[f32; 3]>,
}

impl TreeNode {
    /// Its place in its parent as a column-major matrix, the identity for the root.
    pub(crate) fn local(&self) -> [f32; 16] {
        let mut m = self.matrix.unwrap_or([
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]);
        if let Some(t) = self.translation {
            m[12..15].copy_from_slice(&t);
        }
        m
    }
}

/// What the glb trees of some models need of a document: each model they reach, with
/// its name, origin, unit, uses and pivoted shape parts. Kept by an
/// [`Export`](crate::Export) so that it makes each tree only when it writes its glb.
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
    /// Its pivoted shape parts: name and pivot.
    pivots: Vec<(String, [f32; 3])>,
}

impl GraphModel {
    /// Whether its glb has a node for each part: when it uses models or has pivots.
    fn has_parts(&self) -> bool {
        !self.uses.is_empty() || !self.pivots.is_empty()
    }
}

impl Graph {
    /// The graph of `roots` and the models they use. Fails when a root with parts would
    /// make more than [`MAX_NODES`] nodes.
    pub(crate) fn new(doc: &Document, roots: &[Entry]) -> Result<Graph> {
        let mut models = HashMap::new();
        // The nodes under each model, counted before any is made: a pivoted use
        // makes two, its pivot and the used model.
        let mut count: HashMap<Entry, usize> = HashMap::new();
        for e in postorder(doc, roots) {
            let pivots: Vec<(String, [f32; 3])> = match doc.source(e) {
                Source::Shapes(m) => m.pivots.iter().map(|p| (p.name.clone(), p.point)).collect(),
                _ => Vec::new(),
            };
            let n = uses(doc, e).iter().fold(1 + pivots.len(), |sum, u| {
                sum.saturating_add(count[&u.model])
                    .saturating_add(usize::from(u.pivot.is_some()))
            });
            count.insert(e, n);
            let (origin, unit) = placement(doc, e);
            models.insert(
                e,
                GraphModel {
                    name: doc.source(e).name().to_owned(),
                    origin,
                    unit,
                    uses: uses(doc, e).to_vec(),
                    pivots,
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

    /// The name of the model `e`.
    pub(crate) fn name(&self, e: Entry) -> &str {
        &self.models[&e].name
    }

    /// The nodes of `root`'s glb tree: 0 for a model without parts.
    pub(crate) fn node_count(&self, root: Entry) -> usize {
        match self.models.get(&root) {
            Some(m) if m.has_parts() => self.count.get(&root).copied().unwrap_or(0),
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

/// The glb tree of `root`, or `None` when it has no parts. `graph` holds `root`,
/// whose nodes it has counted.
///
/// Nodes are named by path, `MODEL/PART/SUBPART`: the root is the model's name, and
/// each part's node its parent part's path, a slash and the part's name. Under a node,
/// the pivoted shape parts come first, then the parts that use models, in the order
/// written. A pivoted part that uses a model has two nodes: `PATH`, at the pivot and
/// without a mesh, and under it `PATH:rest`, which places the used model around the
/// pivot and has the used model's parts as `PATH/SUBPART`.
pub(crate) fn tree(graph: &Graph, root: Entry) -> Option<Tree> {
    if !graph.models[&root].has_parts() {
        return None;
    }
    let mut order = graph.postorder(root);
    // The model's mesh first, then those of the models it uses.
    order.rotate_right(1);
    let mut parts: Vec<(String, Entry, MeshPart)> = order
        .iter()
        .map(|&e| (graph.models[&e].name.clone(), e, MeshPart::Own))
        .collect();
    let mut part_of: HashMap<(Entry, MeshPart), usize> = parts
        .iter()
        .enumerate()
        .map(|(i, &(_, e, p))| ((e, p), i))
        .collect();
    let mut part = |e: Entry, p: MeshPart, name: &str| -> usize {
        *part_of.entry((e, p)).or_insert_with(|| {
            parts.push((name.to_owned(), e, p));
            parts.len() - 1
        })
    };
    let name = graph.models[&root].name.clone();
    let mut nodes = vec![TreeNode {
        name: name.clone(),
        part: part(root, MeshPart::Own, &name),
        matrix: None,
        translation: None,
        parent: None,
        children: Vec::new(),
        pivot: None,
    }];
    let mut stack = vec![(0usize, root, name)];
    while let Some((n, e, path)) = stack.pop() {
        let model = &graph.models[&e];
        let meters = |p: [f32; 3]| [0, 1, 2].map(|i| (p[i] - model.origin[i]) * model.unit);
        let add = |nodes: &mut Vec<TreeNode>, node: TreeNode| {
            let index = nodes.len();
            let parent = node.parent.unwrap_or(n);
            nodes.push(node);
            nodes[parent].children.push(index);
            index
        };
        for (i, (pname, point)) in model.pivots.iter().enumerate() {
            let name = format!("{path}/{pname}");
            let node = TreeNode {
                part: part(e, MeshPart::Pivoted(i), &name),
                name,
                matrix: None,
                translation: Some(meters(*point)),
                parent: Some(n),
                children: Vec::new(),
                pivot: Some(*point),
            };
            add(&mut nodes, node);
        }
        for u in &model.uses {
            let name = format!("{path}/{}", u.name);
            let used = &graph.models[&u.model].name;
            match u.pivot {
                None => {
                    let node = TreeNode {
                        name: name.clone(),
                        part: part(u.model, MeshPart::Own, used),
                        matrix: Some(u.transform.gltf_matrix(meters(u.at))),
                        translation: None,
                        parent: Some(n),
                        children: Vec::new(),
                        pivot: None,
                    };
                    let index = add(&mut nodes, node);
                    stack.push((index, u.model, name));
                }
                Some(point) => {
                    let pivot = TreeNode {
                        name: name.clone(),
                        part: part(u.model, MeshPart::Empty, &name),
                        matrix: None,
                        translation: Some(meters(point)),
                        parent: Some(n),
                        children: Vec::new(),
                        pivot: Some(point),
                    };
                    let p = add(&mut nodes, pivot);
                    let from = [0, 1, 2].map(|i| (u.at[i] - point[i]) * model.unit);
                    let rest = TreeNode {
                        name: format!("{name}:rest"),
                        part: part(u.model, MeshPart::Own, used),
                        matrix: Some(u.transform.gltf_matrix(from)),
                        translation: None,
                        parent: Some(p),
                        children: Vec::new(),
                        pivot: None,
                    };
                    let index = add(&mut nodes, rest);
                    stack.push((index, u.model, name));
                }
            }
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
    /// What of its key's material the preview shows (#35).
    pub look: Look,
    /// The ambient occlusion level of each corner, 0 to 3 (#36): 3 but for a voxel
    /// model with `ao=on`.
    pub ao: [u8; 3],
}

/// How many triangles [`triangles`] gives for `root`, counted model by model without
/// keeping them: `None` past `max`, as there.
pub(crate) fn triangle_count(doc: &Document, root: Entry, max: u64) -> Option<u64> {
    let mut whole: HashMap<Entry, u64> = HashMap::new();
    for e in postorder(doc, &[root]) {
        let mut count = own_triangles(doc, e, max).map(|(o, c)| (o.len() + c.len()) as u64)?;
        for u in uses(doc, e) {
            count = count.saturating_add(whole[&u.model]);
        }
        if count > max {
            return None;
        }
        whole.insert(e, count);
    }
    whole.get(&root).copied()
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
                        look: t.look,
                        ao: t.ao,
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
                    let (color, look) = palette
                        .keys
                        .get(q.cell as usize - 1)
                        .map_or((Color::TRANSPARENT, Look::default()), |&(k, c)| {
                            (c, palette.look(k))
                        });
                    let mut normal = [0.0; 3];
                    normal[q.axis] = if q.positive { 1.0 } else { -1.0 };
                    let v = q.corners.map(|c| c.map(|v| v as f32));
                    for t in q.triangles() {
                        out.push(Tri {
                            corners: t.map(|k| v[k]),
                            normal,
                            color,
                            look,
                            ao: t.map(|k| q.ao[k]),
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
                            look: palette.look(key),
                            ao: [3; 3],
                        }
                    })
                    .collect()
            };
            (lit(o), lit(c))
        }
        Source::Terrain(t) => terrain::triangles(t, &doc.palettes[t.palette], max)?,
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

/// What [`find_pivot`] finds at a path of parts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PivotAt {
    /// A pivoted part: where its pivot sits in its parent node, in meters, and the
    /// meters of a unit of the model whose part it is.
    Found { rest: [f32; 3], unit: f32 },
    /// No pivoted part at the path, or a part there without a pivot.
    Missing,
    /// More than one part of a model has the name at that place in the path: the
    /// index of the name in the path.
    Ambiguous(usize),
}

/// The pivoted part at `path` under `root`, `PART/SUBPART` as glb nodes name them,
/// found by walking the models along the path: as its glb tree names it, without
/// making the tree.
pub(crate) fn find_pivot(doc: &Document, root: Entry, path: &[&str]) -> PivotAt {
    let mut e = root;
    for (i, name) in path.iter().enumerate() {
        let (origin, unit) = placement(doc, e);
        let meters = |p: [f32; 3]| [0, 1, 2].map(|k| (p[k] - origin[k]) * unit);
        let shapes: Vec<[f32; 3]> = match doc.source(e) {
            Source::Shapes(m) => m
                .pivots
                .iter()
                .filter(|p| p.name == *name)
                .map(|p| p.point)
                .collect(),
            _ => Vec::new(),
        };
        let used: Vec<&Use> = uses(doc, e).iter().filter(|u| u.name == *name).collect();
        if shapes.len() + used.len() > 1 {
            return PivotAt::Ambiguous(i);
        }
        let last = i + 1 == path.len();
        match (shapes.first(), used.first()) {
            (Some(&point), _) if last => {
                return PivotAt::Found {
                    rest: meters(point),
                    unit,
                };
            }
            (_, Some(u)) if last => {
                return match u.pivot {
                    Some(point) => PivotAt::Found {
                        rest: meters(point),
                        unit,
                    },
                    None => PivotAt::Missing,
                };
            }
            (_, Some(u)) => e = u.model,
            _ => return PivotAt::Missing,
        }
    }
    PivotAt::Missing
}

/// A map from a model's units to the root's, in [`pivots`].
type ToRoot<'a> = std::rc::Rc<dyn Fn([f32; 3]) -> [f32; 3] + 'a>;

/// The pivots of `root`'s parts and of the parts of the models it uses, however deeply,
/// in `root`'s units: at most [`MAX_NODES`] of them, from at most [`MAX_NODES`] models
/// visited.
pub(crate) fn pivots(doc: &Document, root: Entry) -> Vec<[f32; 3]> {
    let mut out = Vec::new();
    let mut stack: Vec<(Entry, ToRoot)> = vec![(root, std::rc::Rc::new(|p| p))];
    let mut visited = 0;
    while let Some((e, to_root)) = stack.pop() {
        visited += 1;
        if visited > MAX_NODES || out.len() >= MAX_NODES {
            break;
        }
        let Source::Shapes(m) = doc.source(e) else {
            continue;
        };
        out.extend(m.pivots.iter().map(|p| to_root(p.point)));
        out.extend(m.uses.iter().filter_map(|u| u.pivot).map(|p| to_root(p)));
        for u in m.uses.iter().rev() {
            let (origin, unit) = placement(doc, u.model);
            let k = unit / m.unit;
            let (at, transform, parent) = (u.at, u.transform, to_root.clone());
            stack.push((
                u.model,
                std::rc::Rc::new(move |q| {
                    let local = [0, 1, 2].map(|i| (q[i] - origin[i]) * k);
                    let v = transform.apply(local);
                    parent([at[0] + v[0], at[1] + v[1], at[2] + v[2]])
                }),
            ));
        }
    }
    out.truncate(MAX_NODES);
    out
}

/// How deeply [`posed_triangles`] follows uses, which it walks recursively.
const MAX_POSED_DEPTH: usize = 256;

/// A pivot node's pose in the units of the model whose part it is: the pivot `from`
/// goes to `to`, turned by `rotation` and scaled by `scale` about it.
struct Posed {
    from: [f32; 3],
    to: [f64; 3],
    rotation: [f64; 4],
    scale: [f64; 3],
}

impl Posed {
    fn new(from: [f32; 3], pose: &crate::clip::Pose, origin: [f32; 3], unit: f32) -> Posed {
        Posed {
            from,
            to: [0, 1, 2]
                .map(|i| f64::from(pose.translation[i]) / f64::from(unit) + f64::from(origin[i])),
            rotation: pose.rotation.map(f64::from),
            scale: pose.scale.map(f64::from),
        }
    }

    fn turn(&self, v: [f64; 3]) -> [f64; 3] {
        let [x, y, z, w] = self.rotation;
        // v + 2w (q × v) + 2 q × (q × v), q the vector part.
        let t = [
            2.0 * (y * v[2] - z * v[1]),
            2.0 * (z * v[0] - x * v[2]),
            2.0 * (x * v[1] - y * v[0]),
        ];
        [
            v[0] + w * t[0] + (y * t[2] - z * t[1]),
            v[1] + w * t[1] + (z * t[0] - x * t[2]),
            v[2] + w * t[2] + (x * t[1] - y * t[0]),
        ]
    }

    fn apply(&self, t: &Tri) -> Tri {
        let corners = t.corners.map(|q| {
            let d = [0, 1, 2].map(|i| (f64::from(q[i]) - f64::from(self.from[i])) * self.scale[i]);
            let r = self.turn(d);
            [0, 1, 2].map(|i| (self.to[i] + r[i]) as f32)
        });
        // Normals take the inverse scale; a mirroring scale turns the faces over. A
        // zero scale flattens the part: that axis drops from its normals, and a face
        // the scale collapses keeps its own, as a glTF viewer draws it.
        let n = self.turn([0, 1, 2].map(|i| {
            let s = self.scale[i];
            if s == 0.0 {
                0.0
            } else {
                f64::from(t.normal[i]) / s
            }
        }));
        let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        let normal = if length > 0.0 {
            n.map(|v| (v / length) as f32)
        } else {
            t.normal
        };
        let flip = self.scale.iter().filter(|s| **s < 0.0).count() % 2 == 1;
        Tri {
            corners: if flip {
                [corners[0], corners[2], corners[1]]
            } else {
                corners
            },
            normal,
            color: t.color,
            look: t.look,
            ao: t.ao,
        }
    }
}

/// The triangles of the model of primitives `root` in its units, as [`triangles`]
/// gives them, with each pivoted part that `poses` names (by glb node name) moved as
/// its pose says. `None` as for [`triangles`], and past [`MAX_NODES`] parts or uses
/// nested more than [`MAX_POSED_DEPTH`] deep. Posing moves triangles and makes none,
/// so there are as many as [`triangle_count`] counts, which callers check first.
pub(crate) fn posed_triangles(
    doc: &Document,
    root: Entry,
    poses: &[crate::clip::Pose],
    max: u64,
) -> Option<(Vec<Tri>, Vec<Tri>)> {
    let name = doc.source(root).name().to_owned();
    // Every part visited is a glb node: at most [`MAX_NODES`] of them.
    let mut visits = 0usize;
    walk_posed(doc, root, &name, poses, max, &mut visits, 0)
}

fn walk_posed(
    doc: &Document,
    e: Entry,
    path: &str,
    poses: &[crate::clip::Pose],
    max: u64,
    visits: &mut usize,
    depth: usize,
) -> Option<(Vec<Tri>, Vec<Tri>)> {
    *visits += 1;
    if *visits > MAX_NODES || depth > MAX_POSED_DEPTH {
        return None;
    }
    let pose_of = |name: &str| poses.iter().find(|p| p.node == name);
    let Source::Shapes(m) = doc.source(e) else {
        return own_triangles(doc, e, max);
    };
    let palette = &doc.palettes[m.palette];
    let (origin, unit) = (m.origin, m.unit);
    let lit = |part: &ShapeModel| -> Option<(Vec<Tri>, Vec<Tri>)> {
        let (o, c) = primitive::triangles(part, palette, max)?;
        let color = |key: u16| {
            let key = part.keys[key as usize];
            palette
                .keys
                .iter()
                .find(|(k, _)| *k == key)
                .map_or(Color::TRANSPARENT, |&(_, c)| c)
        };
        let list = |l: Vec<primitive::Triangle>| -> Vec<Tri> {
            l.into_iter()
                .map(|t| Tri {
                    corners: t.corners,
                    normal: t.normal,
                    color: color(t.key),
                    look: palette.look(part.keys[t.key as usize]),
                    ao: [3; 3],
                })
                .collect()
        };
        Some((list(o), list(c)))
    };
    // The shapes no pose moves, then each moved shape alone.
    let moved: Vec<(usize, Posed)> = m
        .pivots
        .iter()
        .filter_map(|p| {
            let pose = pose_of(&format!("{path}/{}", p.name))?;
            Some((p.shape, Posed::new(p.point, pose, origin, unit)))
        })
        .collect();
    let still = ShapeModel {
        shapes: (0..m.shapes.len())
            .filter(|i| !moved.iter().any(|(s, _)| s == i))
            .map(|i| m.shapes[i].clone())
            .collect(),
        uses: Vec::new(),
        pivots: Vec::new(),
        ..m.clone()
    };
    let (mut opaque, mut clear) = lit(&still)?;
    for (shape, posed) in &moved {
        let piece = ShapeModel {
            shapes: vec![m.shapes[*shape].clone()],
            uses: Vec::new(),
            pivots: Vec::new(),
            ..m.clone()
        };
        let (o, c) = lit(&piece)?;
        opaque.extend(o.iter().map(|t| posed.apply(t)));
        clear.extend(c.iter().map(|t| posed.apply(t)));
    }
    for u in &m.uses {
        let child = format!("{path}/{}", u.name);
        let (co, cc) = walk_posed(doc, u.model, &child, poses, max, visits, depth + 1)?;
        let (o, k) = placement(doc, u.model);
        let k = k / unit;
        let posed = u
            .pivot
            .and_then(|point| Some(Posed::new(point, pose_of(&child)?, origin, unit)));
        let place = |t: &Tri| {
            let corners = t.corners.map(|q| {
                let local = [0, 1, 2].map(|i| (q[i] - o[i]) * k);
                let v = u.transform.apply(local);
                [u.at[0] + v[0], u.at[1] + v[1], u.at[2] + v[2]]
            });
            let placed = Tri {
                corners: if u.transform.flip {
                    [corners[0], corners[2], corners[1]]
                } else {
                    corners
                },
                normal: u.transform.apply_normal(t.normal),
                color: t.color,
                look: t.look,
                ao: t.ao,
            };
            match &posed {
                Some(p) => p.apply(&placed),
                None => placed,
            }
        };
        let kept = |t: &Tri| !primitive::collapsed(t.corners);
        opaque.extend(co.iter().map(place).filter(kept));
        clear.extend(cc.iter().map(place).filter(kept));
    }
    let finite = |t: &Tri| t.corners.iter().flatten().all(|v| v.is_finite());
    opaque
        .iter()
        .chain(&clear)
        .all(finite)
        .then_some((opaque, clear))
}

#[cfg(test)]
mod posed_tests {
    use super::*;

    const TEXT: &str = "palette p\n  w #6b4423\nmodel lid palette=p unit=1 origin=0,0,0\n  box size=4x4x1 at=-2,0,-2 key=w\nmodel chest palette=p unit=1 origin=0,0,0\n  part base box size=4x4x2 at=-2,0,-2 key=w\n  part lid use=lid at=0,2,0 pivot=0,0,-2\n  part knob box size=1x1x1 at=-0.5,1,2 key=w pivot=0.5,0,0\nclip c model=chest once\n  lid rotate_x 0:0 4:-90 ease=linear\n  knob move 0:0,0,0 4:0,3,0 ease=linear\n";

    fn corners(list: &[Tri]) -> Vec<[[f32; 3]; 3]> {
        let mut out: Vec<_> = list.iter().map(|t| t.corners).collect();
        out.sort_by(|a, b| a.partial_cmp(b).unwrap());
        out
    }

    #[test]
    fn at_rest_the_posed_triangles_are_the_model_s() {
        let doc = Document::parse(TEXT).unwrap();
        let e = doc.find("chest").unwrap();
        let (o, _) = triangles(&doc, e, 1 << 20).unwrap();
        let poses = doc.sample("c", 0).unwrap();
        assert_eq!(triangle_count(&doc, e, 1 << 20), Some(o.len() as u64));
        let (p, _) = posed_triangles(&doc, e, &poses, 1 << 20).unwrap();
        let (a, b) = (corners(&o), corners(&p));
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(&b) {
            for (u, v) in x.iter().flatten().zip(y.iter().flatten()) {
                assert!((u - v).abs() < 1e-5, "{x:?} {y:?}");
            }
        }
    }

    #[test]
    fn a_pose_moves_its_part_about_its_pivot() {
        let doc = Document::parse(TEXT).unwrap();
        let e = doc.find("chest").unwrap();
        let poses = doc.sample("c", 4).unwrap();
        let (p, _) = posed_triangles(&doc, e, &poses, 1 << 20).unwrap();
        let top = p
            .iter()
            .flat_map(|t| t.corners)
            .fold(f32::MIN, |m, c| m.max(c[1]));
        // The lid, turned up about its back edge at y 2, z -2, reaches 4 units up.
        assert!((top - 6.0).abs() < 1e-4, "{top}");
        // The knob, moved 3 up, sits at y 4..5 and z 2..3.
        assert!(
            p.iter()
                .flat_map(|t| t.corners)
                .any(|c| (c[1] - 5.0).abs() < 1e-5 && (c[2] - 3.0).abs() < 1e-5)
        );
        // Turned faces keep outward normals: the lid's top now faces the back, -Z.
        assert!(p.iter().any(|t| t.normal[2] < -0.99));
    }

    /// Column-major `a b`.
    fn mul(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
        let mut out = [0.0; 16];
        for c in 0..4 {
            for r in 0..4 {
                out[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
            }
        }
        out
    }

    /// glTF's `T R S`, column-major.
    fn trs(p: &crate::clip::Pose) -> [f64; 16] {
        let [x, y, z, w] = p.rotation.map(f64::from);
        let r = [
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y + z * w),
                2.0 * (x * z - y * w),
            ],
            [
                2.0 * (x * y - z * w),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z + x * w),
            ],
            [
                2.0 * (x * z + y * w),
                2.0 * (y * z - x * w),
                1.0 - 2.0 * (x * x + y * y),
            ],
        ];
        let s = p.scale.map(f64::from);
        let t = p.translation.map(f64::from);
        let mut m = [0.0; 16];
        for c in 0..3 {
            for row in 0..3 {
                m[c * 4 + row] = r[c][row] * s[c];
            }
        }
        m[12..15].copy_from_slice(&t);
        m[15] = 1.0;
        m
    }

    #[test]
    fn the_posed_triangles_are_what_the_glb_tree_draws() {
        // A pivot inside a used model of another unit and origin, a mirroring scale
        // and a turn: the glb's nodes, posed by `sample`, draw the posed triangles.
        let text = "palette p\n  w #6b4423\n\
            model arm palette=p unit=0.5 origin=1,0,1\n  \
              part bar box size=4x2x1 at=1,0,1 key=w\n  \
              part claw wedge size=2x2x2 at=5,0,1 key=w pivot=0,1,0\n\
            model robot palette=p unit=0.25 origin=0,0,0\n  \
              part base box size=8x8x4 at=-4,0,-4 key=w\n  \
              part arm use=arm at=0,4,0 rotate=0,90,0 pivot=0,0,0\n\
            clip c model=robot once\n  \
              arm rotate_z 0:0 6:30 ease=linear\n  \
              arm/claw rotate_x 0:0 6:-45 ease=linear\n  \
              arm/claw scale 0:1,1,1 6:-1,1,1\n  \
              arm move 0:0,0,0 6:1,2,0 ease=linear\n";
        let doc = Document::parse(text).unwrap();
        let e = doc.find("robot").unwrap();
        let poses = doc.sample("c", 6).unwrap();
        let (o, _) = posed_triangles(&doc, e, &poses, 1 << 20).unwrap();
        let (origin, unit) = placement(&doc, e);
        let key = |p: [f64; 3]| p.map(|v| (v * 1000.0).round() as i64);
        let mut posed: Vec<[i64; 3]> = o
            .iter()
            .flat_map(|t| t.corners)
            .map(|q| key([0, 1, 2].map(|i| f64::from((q[i] - origin[i]) * unit))))
            .collect();
        let graph = Graph::new(&doc, &[e]).unwrap();
        let tree = tree(&graph, e).unwrap();
        let mut vertices = 0;
        let built = build(
            &doc,
            &[e],
            None,
            &Limits::default(),
            &mut vertices,
            false,
            true,
        )
        .unwrap();
        let mut world: Vec<[f64; 16]> = Vec::new();
        let mut drawn: Vec<[i64; 3]> = Vec::new();
        for n in &tree.nodes {
            let local = match poses.iter().find(|p| p.node == n.name) {
                Some(p) => trs(p),
                None => n.local().map(f64::from),
            };
            let m = match n.parent {
                Some(parent) => mul(&world[parent], &local),
                None => local,
            };
            world.push(m);
            let (_, entry, piece) = &tree.parts[n.part];
            let mesh = match piece {
                MeshPart::Own => built.node_mesh(*entry),
                MeshPart::Pivoted(i) => built.piece(*entry, *i),
                MeshPart::Empty => continue,
            };
            for p in &mesh.positions {
                let p = p.map(f64::from);
                drawn.push(key([0, 1, 2].map(|r| {
                    m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r]
                })));
            }
        }
        posed.sort_unstable();
        posed.dedup();
        drawn.sort_unstable();
        drawn.dedup();
        assert_eq!(posed, drawn);
    }
}
