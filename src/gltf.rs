//! Binary glTF 2.0 (`.glb`), written with the crate's own JSON.
//!
//! One scene with a node per model at its origin, and a mesh per model with
//! POSITION, NORMAL, TEXCOORD_0 and `u32` indices. A part that uses another model is
//! a child node with its own matrix that refers to that model's mesh, written once
//! however many nodes share it. One opaque material samples the palette
//! texture, embedded as PNG, with nearest filtering and clamped edges; translucent
//! keys use a second material with `alphaMode: BLEND`. Nothing depends on the time
//! or the platform, so the same document gives the same bytes. A model's clips are
//! animations of its pivot nodes, keyed in seconds, their ticks a second in `extras`.

use std::fmt::Write as _;

use crate::clip::Channel;
use crate::json::quote;
use crate::mesh::Mesh;
use crate::scatter::Instance;
use crate::{Error, ErrorCode, Result};

const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;
const FLOAT: u32 = 5126;
const UNSIGNED_INT: u32 = 5125;
const NEAREST: u32 = 9728;
const CLAMP_TO_EDGE: u32 = 33071;

/// A mesh to write: its name and its data.
pub(crate) struct Part<'a> {
    pub name: &'a str,
    pub mesh: &'a Mesh,
}

/// A node: its name, the index of its part in the parts written, its matrix when it
/// is not the identity, and its children's indices among the nodes.
pub(crate) struct Node<'a> {
    pub name: &'a str,
    pub part: usize,
    pub matrix: Option<[f32; 16]>,
    pub children: Vec<usize>,
    /// Its translation, turn and uniform scale, for a node placed without a matrix.
    pub trs: Option<Instance>,
    /// Instances of its mesh, written with `EXT_mesh_gpu_instancing`.
    pub instances: Option<&'a [Instance]>,
}

/// A clip as a glTF animation (#33): its name, whether it loops and its ticks a
/// second, kept in `extras`, and its channels, each with the index of its node among
/// the nodes written.
pub(crate) struct Animation<'a> {
    pub name: &'a str,
    pub looping: bool,
    pub tick_rate: u32,
    pub channels: Vec<Channel>,
}

/// The shortest decimal that reads back as `v`, as JSON takes it.
fn number(v: f32) -> String {
    // Rust prints the shortest round-trip form without an exponent; `-0` is valid.
    format!("{v}")
}

fn vec3(v: [f32; 3]) -> String {
    format!("[{},{},{}]", number(v[0]), number(v[1]), number(v[2]))
}

struct Writer {
    bin: Vec<u8>,
    views: Vec<String>,
    accessors: Vec<String>,
}

impl Writer {
    fn align(&mut self) {
        while self.bin.len() % 4 != 0 {
            self.bin.push(0);
        }
    }

    /// Adds a buffer view of `bytes`, returning its index.
    fn view(&mut self, bytes: &[u8], target: Option<u32>) -> usize {
        self.align();
        let offset = self.bin.len();
        self.bin.extend_from_slice(bytes);
        let mut view = format!(
            "{{\"buffer\":0,\"byteOffset\":{offset},\"byteLength\":{}",
            bytes.len()
        );
        if let Some(t) = target {
            let _ = write!(view, ",\"target\":{t}");
        }
        view.push('}');
        self.views.push(view);
        self.views.len() - 1
    }

    fn accessor(
        &mut self,
        view: usize,
        component: u32,
        count: usize,
        kind: &str,
        extra: &str,
    ) -> usize {
        self.accessors.push(format!(
            "{{\"bufferView\":{view},\"componentType\":{component},\"count\":{count},\"type\":\"{kind}\"{extra}}}"
        ));
        self.accessors.len() - 1
    }
}

/// Writes `parts` and the palette texture `png` as one `.glb` file, a node and a scene
/// root per part.
pub(crate) fn glb(parts: &[Part], png: Option<&[u8]>) -> Result<Vec<u8>> {
    let nodes: Vec<Node> = parts
        .iter()
        .enumerate()
        .map(|(i, p)| Node {
            name: p.name,
            part: i,
            matrix: None,
            children: Vec::new(),
            trs: None,
            instances: None,
        })
        .collect();
    let roots: Vec<usize> = (0..nodes.len()).collect();
    glb_tree(parts, &nodes, &roots, png, &[])
}

/// Writes `parts`, the tree of `nodes` whose scene roots are `roots`, and the palette
/// texture `png` as one `.glb` file. A part with no triangles has no mesh.
pub(crate) fn glb_tree(
    parts: &[Part],
    tree: &[Node],
    roots: &[usize],
    png: Option<&[u8]>,
    animations: &[Animation],
) -> Result<Vec<u8>> {
    let mut w = Writer {
        bin: Vec::new(),
        views: Vec::new(),
        accessors: Vec::new(),
    };
    let any_opaque = parts.iter().any(|p| p.mesh.translucent_start > 0);
    let any_clear = parts
        .iter()
        .any(|p| !p.mesh.translucent_indices().is_empty());
    let any_water = parts.iter().any(|p| p.mesh.water > 0);
    let opaque_material = any_opaque.then_some(0);
    let clear_material = any_clear.then_some(any_opaque as usize);
    let water_material = any_water.then_some(any_opaque as usize + any_clear as usize);
    let mut meshes = Vec::new();
    // The index of each part's mesh among those written.
    let mut mesh_of = Vec::with_capacity(parts.len());
    for part in parts {
        let mesh = part.mesh;
        if let Some(bounds) = mesh.bounds() {
            let floats = |values: &mut dyn Iterator<Item = f32>| -> Vec<u8> {
                values.flat_map(f32::to_le_bytes).collect()
            };
            let n = mesh.positions.len();
            let pv = w.view(
                &floats(&mut mesh.positions.iter().flatten().copied()),
                Some(ARRAY_BUFFER),
            );
            let position = w.accessor(
                pv,
                FLOAT,
                n,
                "VEC3",
                &format!(",\"min\":{},\"max\":{}", vec3(bounds.min), vec3(bounds.max)),
            );
            let nv = w.view(
                &floats(&mut mesh.normals.iter().flatten().copied()),
                Some(ARRAY_BUFFER),
            );
            let normal = w.accessor(nv, FLOAT, n, "VEC3", "");
            let tv = w.view(
                &floats(&mut mesh.uvs.iter().flatten().copied()),
                Some(ARRAY_BUFFER),
            );
            let uv = w.accessor(tv, FLOAT, n, "VEC2", "");
            let attributes =
                format!("{{\"POSITION\":{position},\"NORMAL\":{normal},\"TEXCOORD_0\":{uv}}}");
            let mut primitives = Vec::new();
            for (indices, material) in [
                (mesh.opaque_indices(), opaque_material),
                (mesh.translucent_indices(), clear_material),
                (mesh.water_indices(), water_material),
            ] {
                if indices.is_empty() {
                    continue;
                }
                let bytes: Vec<u8> = indices.iter().flat_map(|i| i.to_le_bytes()).collect();
                let iv = w.view(&bytes, Some(ELEMENT_ARRAY_BUFFER));
                let accessor = w.accessor(iv, UNSIGNED_INT, indices.len(), "SCALAR", "");
                primitives.push(format!(
                    "{{\"attributes\":{attributes},\"indices\":{accessor},\"material\":{},\"mode\":4}}",
                    material.unwrap_or(0)
                ));
            }
            meshes.push(format!(
                "{{\"name\":{},\"primitives\":[{}]}}",
                quote(part.name),
                primitives.join(",")
            ));
            mesh_of.push(Some(meshes.len() - 1));
        } else {
            mesh_of.push(None);
        }
    }
    let mut nodes = Vec::with_capacity(tree.len());
    for n in tree {
        let mut node = format!("{{\"name\":{}", quote(n.name));
        if let Some(m) = mesh_of[n.part] {
            let _ = write!(node, ",\"mesh\":{m}");
        }
        if let Some(matrix) = n.matrix {
            let values: Vec<String> = matrix.iter().map(|&v| number(v)).collect();
            let _ = write!(node, ",\"matrix\":[{}]", values.join(","));
        }
        if let Some(t) = n.trs {
            let _ = write!(
                node,
                ",\"translation\":{},\"rotation\":[{}],\"scale\":{}",
                vec3(t.translation),
                t.rotation.map(number).join(","),
                vec3([t.scale; 3])
            );
        }
        if let Some(list) = n.instances {
            let floats = |values: &mut dyn Iterator<Item = f32>| -> Vec<u8> {
                values.flat_map(f32::to_le_bytes).collect()
            };
            let tv = w.view(&floats(&mut list.iter().flat_map(|i| i.translation)), None);
            let mut attributes = format!(
                "\"TRANSLATION\":{}",
                w.accessor(tv, FLOAT, list.len(), "VEC3", "")
            );
            if list.iter().any(|i| i.rotation != [0.0, 0.0, 0.0, 1.0]) {
                let rv = w.view(&floats(&mut list.iter().flat_map(|i| i.rotation)), None);
                let r = w.accessor(rv, FLOAT, list.len(), "VEC4", "");
                let _ = write!(attributes, ",\"ROTATION\":{r}");
            }
            if list.iter().any(|i| i.scale != 1.0) {
                let sv = w.view(&floats(&mut list.iter().flat_map(|i| [i.scale; 3])), None);
                let s = w.accessor(sv, FLOAT, list.len(), "VEC3", "");
                let _ = write!(attributes, ",\"SCALE\":{s}");
            }
            let _ = write!(
                node,
                ",\"extensions\":{{\"EXT_mesh_gpu_instancing\":{{\"attributes\":{{{attributes}}}}}}}"
            );
        }
        if !n.children.is_empty() {
            let list: Vec<String> = n.children.iter().map(|c| c.to_string()).collect();
            let _ = write!(node, ",\"children\":[{}]", list.join(","));
        }
        node.push('}');
        nodes.push(node);
    }
    let mut json = String::new();
    let _ = write!(
        json,
        "{{\"asset\":{{\"version\":\"2.0\",\"generator\":\"meshbox {}\"}}",
        env!("CARGO_PKG_VERSION")
    );
    if tree.iter().any(|n| n.instances.is_some()) {
        json.push_str(",\"extensionsUsed\":[\"EXT_mesh_gpu_instancing\"]");
    }
    let node_list: Vec<String> = roots.iter().map(|i| i.to_string()).collect();
    let _ = write!(
        json,
        ",\"scene\":0,\"scenes\":[{{\"nodes\":[{}]}}],\"nodes\":[{}]",
        node_list.join(","),
        nodes.join(",")
    );
    if !meshes.is_empty() {
        let png = png.ok_or_else(|| {
            Error::new(
                ErrorCode::EncodeError,
                "A mesh needs the palette texture, and the document has none",
            )
        })?;
        let image_view = w.view(png, None);
        let _ = write!(json, ",\"meshes\":[{}]", meshes.join(","));
        let mut materials = Vec::new();
        let pbr = "\"pbrMetallicRoughness\":{\"baseColorTexture\":{\"index\":0},\"metallicFactor\":0,\"roughnessFactor\":1}";
        if any_opaque {
            materials.push(format!("{{\"name\":\"opaque\",{pbr}}}"));
        }
        if any_clear {
            materials.push(format!(
                "{{\"name\":\"translucent\",{pbr},\"alphaMode\":\"BLEND\"}}"
            ));
        }
        if any_water {
            materials.push(format!(
                "{{\"name\":\"water\",{pbr},\"alphaMode\":\"BLEND\"}}"
            ));
        }
        let _ = write!(
            json,
            ",\"materials\":[{}],\"textures\":[{{\"sampler\":0,\"source\":0}}],\"images\":[{{\"bufferView\":{image_view},\"mimeType\":\"image/png\"}}],\"samplers\":[{{\"magFilter\":{NEAREST},\"minFilter\":{NEAREST},\"wrapS\":{CLAMP_TO_EDGE},\"wrapT\":{CLAMP_TO_EDGE}}}]",
            materials.join(",")
        );
    }
    if !animations.is_empty() {
        let mut list = Vec::with_capacity(animations.len());
        for a in animations {
            let mut channels = Vec::with_capacity(a.channels.len());
            let mut samplers = Vec::with_capacity(a.channels.len());
            for (i, c) in a.channels.iter().enumerate() {
                let bytes =
                    |v: &[f32]| -> Vec<u8> { v.iter().flat_map(|f| f.to_le_bytes()).collect() };
                let (min, max) = c
                    .times
                    .iter()
                    .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &t| {
                        (lo.min(t), hi.max(t))
                    });
                let tv = w.view(&bytes(&c.times), None);
                let input = w.accessor(
                    tv,
                    FLOAT,
                    c.times.len(),
                    "SCALAR",
                    &format!(",\"min\":[{}],\"max\":[{}]", number(min), number(max)),
                );
                let vv = w.view(&bytes(&c.values), None);
                let kind = if c.path == "rotation" { "VEC4" } else { "VEC3" };
                let output = w.accessor(vv, FLOAT, c.times.len(), kind, "");
                samplers.push(format!(
                    "{{\"input\":{input},\"output\":{output},\"interpolation\":\"{}\"}}",
                    if c.step { "STEP" } else { "LINEAR" }
                ));
                channels.push(format!(
                    "{{\"sampler\":{i},\"target\":{{\"node\":{},\"path\":\"{}\"}}}}",
                    c.node, c.path
                ));
            }
            list.push(format!(
                "{{\"name\":{},\"channels\":[{}],\"samplers\":[{}],\"extras\":{{\"loop\":{},\"tick_rate\":{}}}}}",
                quote(a.name),
                channels.join(","),
                samplers.join(","),
                a.looping,
                a.tick_rate
            ));
        }
        let _ = write!(json, ",\"animations\":[{}]", list.join(","));
    }
    if !w.views.is_empty() {
        let _ = write!(
            json,
            ",\"accessors\":[{}],\"bufferViews\":[{}],\"buffers\":[{{\"byteLength\":{}}}]",
            w.accessors.join(","),
            w.views.join(","),
            w.bin.len()
        );
    }
    json.push('}');

    let mut json = json.into_bytes();
    while json.len() % 4 != 0 {
        json.push(b' ');
    }
    w.align();
    let has_bin = !w.bin.is_empty();
    let total = 12 + 8 + json.len() + if has_bin { 8 + w.bin.len() } else { 0 };
    let total = u32::try_from(total)
        .map_err(|_| Error::new(ErrorCode::EncodeError, "The glb is larger than 4 GiB"))?;
    let mut out = Vec::with_capacity(total as usize);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&total.to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&json);
    if has_bin {
        out.extend_from_slice(&(w.bin.len() as u32).to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.extend_from_slice(&w.bin);
    }
    Ok(out)
}
