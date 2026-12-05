//! Meshes: plain vertex and index data, ready for a GPU or a file.

/// A triangle mesh: positions, normals and UVs per vertex, and `u32` indices, three
/// per triangle, counter-clockwise seen from the front.
///
/// Positions are in meters, relative to the model's origin. UVs point into the
/// document's [`PaletteTexture`](crate::PaletteTexture). The triangles before
/// [`Mesh::translucent_start`] are opaque; the rest have translucent colors and are
/// drawn with blending, after the opaque ones, a terrain's water last
/// ([`Mesh::water_indices`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    /// Vertex positions in meters.
    pub positions: Vec<[f32; 3]>,
    /// Unit normals, one per vertex.
    pub normals: Vec<[f32; 3]>,
    /// Texture coordinates, `(0, 0)` at the top left of the texture.
    pub uvs: Vec<[f32; 2]>,
    /// Three indices per triangle.
    pub indices: Vec<u32>,
    /// Where the translucent triangles start in [`Mesh::indices`].
    pub translucent_start: usize,
    /// How many indices at the end are a terrain's water (#26), drawn with a material
    /// of its own: see [`Mesh::water_indices`].
    pub(crate) water: usize,
    pub(crate) naive_triangles: u64,
}

/// The counts of a mesh.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MeshStats {
    /// Vertices.
    pub vertices: u64,
    /// Triangles.
    pub triangles: u64,
    /// Triangles that a naive mesher, one quad per visible voxel face, would make.
    pub naive_triangles: u64,
}

/// An axis-aligned box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    /// The smallest x, y and z.
    pub min: [f32; 3],
    /// The largest x, y and z.
    pub max: [f32; 3],
}

impl Mesh {
    /// Welds the vertices of equal position, normal and UV, by their bits (with `-0`
    /// as `0`): the first of each in vertex order stays, and indices point to it.
    pub(crate) fn weld(&mut self) {
        let n = self.positions.len();
        let bits = |v: f32| (v + 0.0).to_bits();
        let mut first: std::collections::HashMap<[u32; 8], u32, Fast> =
            std::collections::HashMap::with_capacity_and_hasher(n, Fast);
        let mut to = Vec::with_capacity(n);
        let mut kept = 0usize;
        for i in 0..n {
            let (p, q, t) = (self.positions[i], self.normals[i], self.uvs[i]);
            let key = [p[0], p[1], p[2], q[0], q[1], q[2], t[0], t[1]].map(bits);
            let index = *first.entry(key).or_insert_with(|| {
                self.positions[kept] = p;
                self.normals[kept] = q;
                self.uvs[kept] = t;
                kept += 1;
                kept as u32 - 1
            });
            to.push(index);
        }
        self.positions.truncate(kept);
        self.normals.truncate(kept);
        self.uvs.truncate(kept);
        for i in &mut self.indices {
            *i = to[*i as usize];
        }
    }

    /// The counts of vertices and triangles.
    pub fn stats(&self) -> MeshStats {
        MeshStats {
            vertices: self.positions.len() as u64,
            triangles: self.indices.len() as u64 / 3,
            naive_triangles: self.naive_triangles,
        }
    }

    /// The box around every vertex, or `None` for an empty mesh.
    pub fn bounds(&self) -> Option<Bounds> {
        let first = *self.positions.first()?;
        let mut b = Bounds {
            min: first,
            max: first,
        };
        for p in &self.positions {
            for (i, &v) in p.iter().enumerate() {
                b.min[i] = b.min[i].min(v);
                b.max[i] = b.max[i].max(v);
            }
        }
        Some(b)
    }

    /// The opaque triangles' indices.
    pub fn opaque_indices(&self) -> &[u32] {
        &self.indices[..self.translucent_start]
    }

    /// The translucent triangles' indices, a terrain's water aside.
    pub fn translucent_indices(&self) -> &[u32] {
        &self.indices[self.translucent_start..self.indices.len() - self.water]
    }

    /// The indices of a terrain's water, the last triangles: drawn after the
    /// translucent ones, with a material of their own. Empty but for a terrain with
    /// water.
    pub fn water_indices(&self) -> &[u32] {
        &self.indices[self.indices.len() - self.water..]
    }

    /// Every vertex attribute and index as little-endian bytes, in a fixed order:
    /// what golden tests hash.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for p in &self.positions {
            p.iter().for_each(|v| out.extend(v.to_le_bytes()));
        }
        for n in &self.normals {
            n.iter().for_each(|v| out.extend(v.to_le_bytes()));
        }
        for t in &self.uvs {
            t.iter().for_each(|v| out.extend(v.to_le_bytes()));
        }
        for i in &self.indices {
            out.extend(i.to_le_bytes());
        }
        out.extend((self.translucent_start as u64).to_le_bytes());
        // Only a mesh with water says so, so that other meshes keep their bytes.
        if self.water > 0 {
            out.extend((self.water as u64).to_le_bytes());
        }
        out
    }
}

/// A fast hash of a vertex's bits for welding: a multiply and a rotate per word, as
/// rustc's own hasher does. Its order never shows, since welding keeps the first of
/// equal vertices in vertex order.
#[derive(Clone, Copy, Default)]
struct Fast;

impl std::hash::BuildHasher for Fast {
    type Hasher = FastHasher;
    fn build_hasher(&self) -> FastHasher {
        FastHasher(0)
    }
}

struct FastHasher(u64);

impl std::hash::Hasher for FastHasher {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(4) {
            let mut word = [0u8; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            self.write_u32(u32::from_le_bytes(word));
        }
    }
    fn write_u32(&mut self, word: u32) {
        self.0 = (self.0.rotate_left(5) ^ u64::from(word)).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
    fn write_usize(&mut self, n: usize) {
        self.write_u32(n as u32);
        self.write_u32((n as u64 >> 32) as u32);
    }
    fn finish(&self) -> u64 {
        self.0
    }
}
