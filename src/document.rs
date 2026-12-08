use crate::clip::{Clip, Pose};
use crate::generate::Generated;
use crate::mesh::Mesh;
use crate::model::{self, Built, MeshPart};
use crate::palette::{Palette, PaletteTexture};
use crate::preview::{self, PreviewOptions};
use crate::primitive::ShapeModel;
use crate::primitive::{self as primitive, Kind};
use crate::scatter::{Instance, InstanceGroup, Instancing, Scatter};
use crate::terrain::{HeightGrid, Terrain};
use crate::voxel::VoxelModel;
use crate::{Error, ErrorCode, Image, Limits, Result, gltf, png, text};

/// The most variants [`Document::variants`] makes at once.
pub const MAX_VARIANTS: u32 = 256;

/// A parsed meshbox file: its palettes and its models.
///
/// ```
/// use meshbox::Document;
///
/// let document = Document::parse(
///     "palette p\n  r #ff0000\n\nvoxels dot 1x1x1 palette=p\n  level 0\n    r\n",
/// )?;
/// assert_eq!(document.model("dot").unwrap().voxel(0, 0, 0), Some('r'));
/// # Ok::<(), meshbox::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    pub(crate) palettes: Vec<Palette>,
    pub(crate) models: Vec<VoxelModel>,
    pub(crate) shape_models: Vec<ShapeModel>,
    pub(crate) terrains: Vec<Terrain>,
    /// The models made by generators, each also a model of the same name.
    pub(crate) generated: Vec<Generated>,
    /// Every model, of voxels or of primitives, in definition order.
    pub(crate) order: Vec<Entry>,
    /// The scatters, in definition order.
    pub(crate) scatters: Vec<Scatter>,
    /// The keyframe clips (#33), in definition order.
    pub(crate) clips: Vec<Clip>,
}

/// A model of a document by kind and index.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Entry {
    Voxels(usize),
    Shapes(usize),
    Terrain(usize),
}

/// A model of either kind.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Source<'a> {
    Voxels(&'a VoxelModel),
    Shapes(&'a ShapeModel),
    Terrain(&'a Terrain),
}

impl<'a> Source<'a> {
    pub(crate) fn name(&self) -> &'a str {
        match self {
            Source::Voxels(m) => &m.name,
            Source::Shapes(m) => &m.name,
            Source::Terrain(m) => &m.name,
        }
    }
}

impl Document {
    /// Parses `text` within the default [`Limits`], returning the first error.
    pub fn parse(text: &str) -> Result<Self> {
        Self::parse_with(text, &Limits::default())
    }

    /// Parses `text` within `limits`, returning the first error.
    pub fn parse_with(text: &str, limits: &Limits) -> Result<Self> {
        text::parse(text, "", limits, None).map_err(|mut errors| errors.swap_remove(0))
    }

    /// Parses `text` within `limits`, reading the files it imports through `loader`,
    /// and returns the first error.
    ///
    /// `import NAME` (or `import "NAME"`) brings in another file's definitions. The
    /// loader gets the name resolved against the importing file's directory, with `/`
    /// between parts and `.` and `..` resolved by name (not by following links), and
    /// decides what it means. Names resolve the same on every platform: `\` is `/`, a
    /// name may start with a drive (`C:/`), and one that starts with `//` is a network
    /// path (`//server/share/...`) whose share `..` does not leave: files on disk, assets embedded in a
    /// game, or anything else. Nothing touches the file system unless the loader does.
    ///
    /// ```
    /// use meshbox::{Document, Error, ErrorCode, Limits};
    ///
    /// let mut loader = |name: &str| match name {
    ///     "shared/palettes.meshbox" => Ok("palette dawn\n  k #1a1c2c\n".to_owned()),
    ///     _ => Err(Error::new(ErrorCode::Io, format!("no file {name}"))),
    /// };
    /// let text = "import shared/palettes.meshbox\nvoxels dot 1x1x1 palette=dawn\n  level 0\n    k\n";
    /// let document = Document::parse_with_loader(text, &Limits::default(), &mut loader)?;
    /// assert!(document.palette("dawn").is_some());
    /// # Ok::<(), Error>(())
    /// ```
    pub fn parse_with_loader(
        text: &str,
        limits: &Limits,
        loader: &mut dyn FnMut(&str) -> Result<String>,
    ) -> Result<Self> {
        text::parse(text, "", limits, Some(loader)).map_err(|mut errors| errors.swap_remove(0))
    }

    /// Parses `text`, the contents of the file `name`, reading its imports through
    /// `loader`, and returns the first error. Imports resolve against `name`'s
    /// directory, and a file that imports itself is a cycle.
    pub fn parse_file_with_loader(
        name: &str,
        text: &str,
        limits: &Limits,
        loader: &mut dyn FnMut(&str) -> Result<String>,
    ) -> Result<Self> {
        text::parse(text, name, limits, Some(loader)).map_err(|mut errors| errors.swap_remove(0))
    }

    /// The palettes, in definition order.
    pub fn palettes(&self) -> &[Palette] {
        &self.palettes
    }

    /// The palette named `name`.
    pub fn palette(&self, name: &str) -> Option<&Palette> {
        self.palettes.iter().find(|p| p.name == name)
    }

    /// The voxel models, in definition order.
    pub fn models(&self) -> &[VoxelModel] {
        &self.models
    }

    /// The voxel model named `name`.
    pub fn model(&self, name: &str) -> Option<&VoxelModel> {
        self.models.iter().find(|m| m.name == name)
    }

    /// The models made of primitives, in definition order.
    pub fn shape_models(&self) -> &[ShapeModel] {
        &self.shape_models
    }

    /// The model of primitives named `name`.
    pub fn shape_model(&self, name: &str) -> Option<&ShapeModel> {
        self.shape_models.iter().find(|m| m.name == name)
    }

    /// The terrains, in definition order.
    pub fn terrains(&self) -> &[Terrain] {
        &self.terrains
    }

    /// The terrain named `name`.
    pub fn terrain(&self, name: &str) -> Option<&Terrain> {
        self.terrains.iter().find(|t| t.name == name)
    }

    /// The models made by generators (`tree`, `bush` and `rock`), in definition order;
    /// each is also a model of the same name.
    pub fn generators(&self) -> &[Generated] {
        &self.generated
    }

    /// The generated model named `name`: its generator, seed and, for a tree, tips.
    pub fn generator(&self, name: &str) -> Option<&Generated> {
        self.generated.iter().find(|t| t.name == name)
    }

    /// The scatters, in definition order.
    pub fn scatters(&self) -> &[Scatter] {
        &self.scatters
    }

    /// The scatter named `name`.
    pub fn scatter(&self, name: &str) -> Option<&Scatter> {
        self.scatters.iter().find(|s| s.name == name)
    }

    /// The keyframe clips (#33), in definition order.
    pub fn clips(&self) -> &[Clip] {
        &self.clips
    }

    /// The clip named `name`.
    pub fn clip(&self, name: &str) -> Option<&Clip> {
        self.clips.iter().find(|c| c.name == name)
    }

    /// The local transform of each node that the clip named `clip` animates, `tick`
    /// ticks from its start (see [`Clip::sample`]): what its glb's animation shows at
    /// that time, for a game that animates the model's nodes itself.
    ///
    /// ```
    /// let document = meshbox::Document::parse(
    ///     "palette p\n  w #8a5a2b\nmodel chest palette=p unit=1\n  \
    ///      part base box size=4x3x2 at=0,0,0 key=w\n  \
    ///      part lid box size=4x3x1 at=0,2,0 key=w pivot=0,0,3\n\
    ///      clip open model=chest once\n  lid rotate_x 0:0 12:-90 ease=linear\n",
    /// )?;
    /// let poses = document.sample("open", 12)?;
    /// assert_eq!(poses[0].node, "chest/lid");
    /// let half = std::f32::consts::FRAC_1_SQRT_2;
    /// assert!((poses[0].rotation[0] + half).abs() < 1e-6);
    /// # Ok::<(), meshbox::Error>(())
    /// ```
    pub fn sample(&self, clip: &str, tick: u64) -> Result<Vec<Pose>> {
        self.clip(clip)
            .map(|c| c.sample(tick))
            .ok_or_else(|| Error::new(ErrorCode::UnknownName, format!("Unknown clip `{clip}`")))
    }

    /// The scatter named `name` as binary glTF, within the default [`Limits`]: see
    /// [`Document::scatter_glb_with`].
    pub fn scatter_glb(&self, name: &str) -> Result<Vec<u8>> {
        self.scatter_glb_with(name, &Limits::default())
    }

    /// The scatter named `name` as binary glTF: a node named after the scatter, at the
    /// terrain's origin, with a child node for each model drawn. With
    /// [`Instancing::Gpu`], that node draws the model's mesh once per instance through
    /// `EXT_mesh_gpu_instancing` (`TRANSLATION`, and `ROTATION` and `SCALE` when any
    /// instance is turned or scaled); with [`Instancing::Nodes`], it has a child node
    /// `MODEL_N` per instance, with its translation, rotation and scale. Each mesh is
    /// written once. The terrain itself is not in it.
    pub fn scatter_glb_with(&self, name: &str, limits: &Limits) -> Result<Vec<u8>> {
        let scatter = self.find_scatter(name)?;
        let made = self.scatter_variants(scatter, limits)?;
        let mut meshes = Vec::with_capacity(scatter.groups.len());
        let mut vertices = 0u64;
        for g in &scatter.groups {
            let from = self.group_document(&made, g);
            let mesh = from.mesh_with(&g.model, limits)?;
            vertices += mesh.positions.len() as u64;
            if vertices > limits.max_vertices {
                return Err(Error::new(
                    ErrorCode::LimitExceeded,
                    format!(
                        "The meshes of scatter `{name}` have more vertices than the limit of {}",
                        limits.max_vertices
                    ),
                ));
            }
            meshes.push(mesh);
        }
        let texture = self.palette_texture_with(limits)?;
        let png = texture.as_ref().map(|t| png::encode(t.image()));
        let looks = gltf::Looks::new(&self.palettes, texture.as_ref());
        let empty = Mesh::default();
        let mut parts = vec![gltf::Part {
            name: &scatter.name,
            mesh: &empty,
        }];
        parts.extend(
            scatter
                .groups
                .iter()
                .zip(&meshes)
                .map(|(g, mesh)| gltf::Part {
                    name: &g.model,
                    mesh,
                }),
        );
        let instance_names: Vec<Vec<String>> = match scatter.instancing {
            Instancing::Gpu => Vec::new(),
            Instancing::Nodes => scatter
                .groups
                .iter()
                .map(|g| {
                    (0..g.instances.len())
                        .map(|k| format!("{}_{k}", g.model))
                        .collect()
                })
                .collect(),
        };
        let mut nodes = vec![gltf::Node {
            name: &scatter.name,
            part: 0,
            matrix: None,
            children: Vec::new(),
            trs: None,
            instances: None,
        }];
        for (i, g) in scatter.groups.iter().enumerate() {
            let at = nodes.len();
            nodes[0].children.push(at);
            match scatter.instancing {
                Instancing::Gpu => nodes.push(gltf::Node {
                    name: &g.model,
                    part: i + 1,
                    matrix: None,
                    children: Vec::new(),
                    trs: None,
                    instances: meshes[i].bounds().map(|_| g.instances.as_slice()),
                }),
                Instancing::Nodes => {
                    nodes.push(gltf::Node {
                        name: &g.model,
                        part: 0,
                        matrix: None,
                        children: (at + 1..=at + g.instances.len()).collect(),
                        trs: None,
                        instances: None,
                    });
                    for (k, instance) in g.instances.iter().enumerate() {
                        nodes.push(gltf::Node {
                            name: &instance_names[i][k],
                            part: i + 1,
                            matrix: None,
                            children: Vec::new(),
                            trs: Some(*instance),
                            instances: None,
                        });
                    }
                }
            }
        }
        gltf::glb_tree(&parts, &nodes, &[0], png.as_deref(), &[], &looks)
    }

    /// The variants of the generated model named `name`, within the default
    /// [`Limits`]: a document with the same palettes whose models are the model made
    /// from the `n` seeds `seed..seed + n` (wrapping), named `NAME_sSEED`, in order.
    /// A rock model's rocks each add the same number to their own seeds.
    ///
    /// ```
    /// let document = meshbox::Document::parse(
    ///     "palette p\n  t #6b4423\n  g #4f8a3a\ntree oak palette=p seed=12\n  trunk height=12 key=t\n  branch levels=2 count=3 jitter=20\n  leaves size=6 keys=g\n",
    /// )?;
    /// let variants = document.variants("oak", 3)?;
    /// assert_eq!(variants.model_names(), ["oak_s12", "oak_s13", "oak_s14"]);
    /// let (first, oak) = (variants.model("oak_s12").unwrap(), document.model("oak").unwrap());
    /// assert_eq!((first.size(), first.solid_count()), (oak.size(), oak.solid_count()));
    /// # Ok::<(), meshbox::Error>(())
    /// ```
    pub fn variants(&self, name: &str, n: u32) -> Result<Document> {
        self.variants_with(name, n, &Limits::default())
    }

    /// The variants of the generated model named `name`, within `limits`: their voxels
    /// count together toward `max_voxels`. `n` is 1 to [`MAX_VARIANTS`].
    pub fn variants_with(&self, name: &str, n: u32, limits: &Limits) -> Result<Document> {
        let made = self.generator(name).ok_or_else(|| {
            let message = if self.find(name).is_ok() {
                format!("Model `{name}` is not generated from a seed, so it has no variants")
            } else {
                format!("Unknown model `{name}`")
            };
            Error::new(ErrorCode::UnknownName, message)
        })?;
        if !(1..=MAX_VARIANTS).contains(&n) {
            return Err(Error::new(
                ErrorCode::InvalidArgument,
                format!("Variants are 1 to {MAX_VARIANTS}, not {n}"),
            ));
        }
        let side = limits.max_voxel_side.min(crate::text::MAX_EXACT_SIDE);
        let mut budget = limits.max_voxels;
        let mut models = Vec::new();
        let mut shape_models = Vec::new();
        let mut order = Vec::with_capacity(n as usize);
        let mut generated = Vec::with_capacity(n as usize);
        for i in 0..n {
            let seed = made.seed.wrapping_add(u64::from(i));
            let variant = format!("{name}_s{seed}");
            let tips = match made.grow(variant.clone(), seed, side, budget) {
                Some(grown) => {
                    let (model, tips) = grown.map_err(|e| {
                        Error::new(ErrorCode::LimitExceeded, e.message(made.noun(), &variant))
                    })?;
                    budget -= model.cells.len() as u64;
                    order.push(Entry::Voxels(models.len()));
                    models.push(model);
                    tips
                }
                None => {
                    let mut model = self.shape_model(name).cloned().ok_or_else(|| {
                        Error::new(ErrorCode::UnknownName, format!("Unknown model `{name}`"))
                    })?;
                    model.name = variant.clone();
                    for shape in &mut model.shapes {
                        if let Kind::Rock { seed, .. } = &mut shape.kind {
                            *seed = seed.wrapping_add(u64::from(i));
                        }
                    }
                    model.bounds = primitive::bounds(&model.shapes);
                    order.push(Entry::Shapes(shape_models.len()));
                    shape_models.push(model);
                    Vec::new()
                }
            };
            generated.push(Generated {
                name: variant,
                seed,
                tips,
                ..made.clone()
            });
        }
        Ok(Document {
            scatters: Vec::new(),
            clips: Vec::new(),
            palettes: self.palettes.clone(),
            order,
            models,
            shape_models,
            terrains: Vec::new(),
            generated,
        })
    }

    /// The corner heights of the terrain named `name` as a physics engine's height
    /// field takes them; see [`HeightGrid`].
    pub fn terrain_heights(&self, name: &str) -> Option<HeightGrid> {
        self.terrain(name).map(Terrain::height_grid)
    }

    /// The names of every model, of voxels, of primitives or a terrain, in definition order:
    /// the order [`Document::export`] and [`Document::preview`] use.
    pub fn model_names(&self) -> Vec<&str> {
        self.sources().map(|s| s.name()).collect::<Vec<_>>()
    }

    fn sources(&self) -> impl Iterator<Item = Source<'_>> {
        self.order.iter().map(|&e| self.source(e))
    }

    pub(crate) fn source(&self, e: Entry) -> Source<'_> {
        match e {
            Entry::Voxels(i) => Source::Voxels(&self.models[i]),
            Entry::Shapes(i) => Source::Shapes(&self.shape_models[i]),
            Entry::Terrain(i) => Source::Terrain(&self.terrains[i]),
        }
    }

    /// The palette texture that every model shares, within the default [`Limits`];
    /// `None` when no palette has a key with a texel.
    pub fn palette_texture(&self) -> Result<Option<PaletteTexture>> {
        self.palette_texture_with(&Limits::default())
    }

    /// The palette texture, within `limits`.
    pub fn palette_texture_with(&self, limits: &Limits) -> Result<Option<PaletteTexture>> {
        PaletteTexture::new(&self.palettes, limits)
    }

    /// The mesh of the model named `name`, within the default [`Limits`].
    pub fn mesh(&self, name: &str) -> Result<Mesh> {
        self.mesh_with(name, &Limits::default())
    }

    /// The mesh of the model named `name`, within `limits`: the models it uses
    /// included, merged in where its parts put them. The vertex limit counts the
    /// meshes of the models it uses too.
    pub fn mesh_with(&self, name: &str, limits: &Limits) -> Result<Mesh> {
        let e = self.find(name)?;
        let texture = self.palette_texture_with(limits)?;
        Ok(model::build(self, &[e], texture.as_ref(), limits, &mut 0, true, false)?.take(e))
    }

    /// The model named `name` as binary glTF, with the palette texture embedded when
    /// the model has faces, within the default [`Limits`].
    pub fn glb(&self, name: &str) -> Result<Vec<u8>> {
        self.glb_with(name, &Limits::default())
    }

    /// The model named `name` as binary glTF, within `limits`. A part that uses
    /// another model is a child node that shares that model's mesh; the limits apply
    /// to the meshes written, not to the merged mesh of [`Document::mesh`].
    pub fn glb_with(&self, name: &str, limits: &Limits) -> Result<Vec<u8>> {
        self.export_entries(&[self.find(name)?], limits, false)?
            .glb(name)
    }

    /// Every model meshed, with the palette texture encoded once, within the default
    /// [`Limits`]: what [`Export::glb_files`] writes from. The vertex limit counts all
    /// the models together.
    pub fn export(&self) -> Result<Export> {
        self.export_with(&Limits::default())
    }

    /// Every model meshed, within `limits`.
    pub fn export_with(&self, limits: &Limits) -> Result<Export> {
        let names = self.model_names();
        self.export_models_with(&names, limits)
    }

    /// The models named in `names` meshed, in that order, within `limits`; the
    /// vertex limit counts them together.
    pub fn export_models_with(&self, names: &[&str], limits: &Limits) -> Result<Export> {
        let selected = names
            .iter()
            .map(|&name| self.find(name))
            .collect::<Result<Vec<_>>>()?;
        self.export_entries(&selected, limits, true)
    }

    /// The models of `selected` meshed, with their whole meshes when `whole`.
    fn export_entries(&self, selected: &[Entry], limits: &Limits, whole: bool) -> Result<Export> {
        let graph = model::Graph::new(self, selected)?;
        let texture = self.palette_texture_with(limits)?;
        let png = texture.as_ref().map(|t| png::encode(t.image()));
        let built = model::build(
            self,
            selected,
            texture.as_ref(),
            limits,
            &mut 0,
            whole,
            true,
        )?;
        let models = selected
            .iter()
            .map(|&e| (self.source(e).name().to_owned(), e))
            .collect();
        Ok(Export {
            models,
            graph,
            built,
            png,
            clips: self.clips.clone(),
            looks: gltf::Looks::new(&self.palettes, texture.as_ref()),
        })
    }

    /// The preview sheet of every model, within the default [`Limits`]: a row per
    /// model with its name and size above four views (front, right, top and a 3/4
    /// view from the front right), then a row per scatter with its scene (see
    /// [`Document::preview_scatter_with`]).
    pub fn preview(&self, options: &PreviewOptions) -> Result<Image> {
        self.preview_with(options, &Limits::default())
    }

    /// The preview sheet of every model and every scatter's scene, within `limits`:
    /// each scene counts toward `max_triangles` on its own, and a scene whose instances
    /// do not fit draws its terrain alone, saying so in its label. Scenes are made one
    /// at a time, as they are drawn.
    pub fn preview_with(&self, options: &PreviewOptions, limits: &Limits) -> Result<Image> {
        preview::check_scale(options)?;
        let models = self.order.clone();
        let scenes = self
            .scatters
            .iter()
            .map(|s| preview::scene(self, s, limits))
            .collect::<Result<Vec<_>>>()?;
        preview::sheet(self, &models, &scenes, options, limits)
    }

    /// The strip of the clip named `name`, within the default [`Limits`]: see
    /// [`Document::preview_clip_with`].
    pub fn preview_clip(&self, name: &str, options: &PreviewOptions) -> Result<Image> {
        self.preview_clip_with(name, options, &Limits::default())
    }

    /// The strip of the clip named `name` within `limits` (#34): its name, model,
    /// length and `loop` or `once` above its model's 3/4 view at each of its frames,
    /// side by side in one box, each under its tick. The frames are every
    /// [`PreviewOptions::frame_step`] ticks from 0, or up to 8 spread over the clip, at most
    /// 32; a `loop` clip's stop before its length, which shows tick 0 again. A sheet
    /// from [`Document::preview_with`] ends with the strip of each clip of a model it
    /// draws.
    ///
    /// ```
    /// use meshbox::{Document, PreviewOptions};
    ///
    /// let document = Document::parse(
    ///     "palette p\n  w #8a5a2b\nmodel chest palette=p unit=1\n  \
    ///      part base box size=4x3x2 at=0,0,0 key=w\n  \
    ///      part lid box size=4x3x1 at=0,2,0 key=w pivot=0,0,3\n\
    ///      clip open model=chest once\n  lid rotate_x 0:0 14:-90 ease=linear\n",
    /// )?;
    /// let strip = document.preview_clip("open", &PreviewOptions::default())?;
    /// assert!(strip.width() > 8 * 40);
    /// # Ok::<(), meshbox::Error>(())
    /// ```
    pub fn preview_clip_with(
        &self,
        name: &str,
        options: &PreviewOptions,
        limits: &Limits,
    ) -> Result<Image> {
        let clip = self
            .clip(name)
            .ok_or_else(|| Error::new(ErrorCode::UnknownName, format!("Unknown clip `{name}`")))?;
        preview::clip_sheet(self, clip, options, limits)
    }

    /// The scene of the scatter named `name`, within the default [`Limits`]: see
    /// [`Document::preview_scatter_with`].
    pub fn preview_scatter(&self, name: &str, options: &PreviewOptions) -> Result<Image> {
        self.preview_scatter_with(name, options, &Limits::default())
    }

    /// The scene of the scatter named `name` within `limits`: its name, terrain and
    /// count of instances above a 3/4 view of the terrain with every instance on it,
    /// `options.scale` pixels a terrain cell. Its triangles, the terrain's and every
    /// instance's, count toward `max_triangles`.
    ///
    /// ```
    /// use meshbox::{Document, PreviewOptions};
    ///
    /// let document = Document::parse(
    ///     "palette p\n  g #4f8a3a\n  s #8f97a3\n\
    ///      terrain field 8x8 palette=p key=g\n  noise cell=4 range=0..1\n\
    ///      rock stone palette=p size=4x3x4 keys=s\n\
    ///      scatter stones on=field seed=1\n  place stone spacing=1 density=0.5\n",
    /// )?;
    /// let scene = document.preview_scatter("stones", &PreviewOptions::default())?;
    /// assert!(scene.width() > 8 * 8);
    /// # Ok::<(), meshbox::Error>(())
    /// ```
    pub fn preview_scatter_with(
        &self,
        name: &str,
        options: &PreviewOptions,
        limits: &Limits,
    ) -> Result<Image> {
        let scatter = self.find_scatter(name)?;
        preview::check_scale(options)?;
        let scene = preview::scene(self, scatter, limits)?;
        if !scene.fits() {
            return Err(Error::new(
                ErrorCode::LimitExceeded,
                format!(
                    "The scene of scatter `{name}` has more triangles than the limit of {}",
                    limits.max_triangles
                ),
            ));
        }
        preview::scene_sheet(self, &scene, options, limits)
    }

    /// The preview sheet of the models named in `names`, in that order, within
    /// `limits`.
    pub fn preview_models_with(
        &self,
        names: &[&str],
        options: &PreviewOptions,
        limits: &Limits,
    ) -> Result<Image> {
        let models = names
            .iter()
            .map(|&name| self.find(name))
            .collect::<Result<Vec<_>>>()?;
        preview::sheet(self, &models, &[], options, limits)
    }

    /// A grid sheet of the models named in `names`, `columns` a row, within `limits`:
    /// each model's name above its 3/4 view, as large as the largest. With
    /// [`Document::variants`], a sheet of a generator's seeds.
    ///
    /// ```
    /// use meshbox::{Document, Limits, PreviewOptions};
    ///
    /// let document = Document::parse(
    ///     "palette p\n  t #6b4423\n  g #4f8a3a\ntree oak palette=p\n  trunk height=8 key=t\n  branch levels=1 count=3\n  leaves size=4 keys=g\n",
    /// )?;
    /// let variants = document.variants("oak", 9)?;
    /// let names = variants.model_names();
    /// let sheet = variants.preview_grid_with(&names, 3, &PreviewOptions::default(), &Limits::default())?;
    /// assert!(sheet.width() > 3 * 64);
    /// # Ok::<(), meshbox::Error>(())
    /// ```
    pub fn preview_grid_with(
        &self,
        names: &[&str],
        columns: u32,
        options: &PreviewOptions,
        limits: &Limits,
    ) -> Result<Image> {
        let models = names
            .iter()
            .map(|&name| self.find(name))
            .collect::<Result<Vec<_>>>()?;
        preview::grid_sheet(self, &models, columns, options, limits)
    }

    fn find_scatter(&self, name: &str) -> Result<&Scatter> {
        self.scatter(name)
            .ok_or_else(|| Error::new(ErrorCode::UnknownName, format!("Unknown scatter `{name}`")))
    }

    /// The variants of each generator that `scatter` places with `variants=`, made
    /// once: a document of the seeds from the generator's own to the highest drawn.
    pub(crate) fn scatter_variants<'s>(
        &self,
        scatter: &'s Scatter,
        limits: &Limits,
    ) -> Result<Vec<(&'s str, Document)>> {
        let mut made: Vec<(&str, Document)> = Vec::new();
        for g in &scatter.groups {
            if g.seed.is_none() || made.iter().any(|(n, _)| *n == g.source) {
                continue;
            }
            let first = self.generator(&g.source).map_or(0, |m| m.seed);
            let n = scatter
                .groups
                .iter()
                .filter(|h| h.source == g.source)
                .filter_map(|h| h.seed)
                .map(|s| s.wrapping_sub(first))
                .max()
                .unwrap_or(0)
                + 1;
            made.push((&g.source, self.variants_with(&g.source, n as u32, limits)?));
        }
        Ok(made)
    }

    /// The document that holds the model `g` draws: its variants', or this one.
    pub(crate) fn group_document<'a>(
        &'a self,
        made: &'a [(&str, Document)],
        g: &InstanceGroup,
    ) -> &'a Document {
        match made.iter().find(|(n, _)| *n == g.source) {
            Some((_, d)) if g.seed.is_some() => d,
            _ => self,
        }
    }

    pub(crate) fn find(&self, name: &str) -> Result<Entry> {
        self.order
            .iter()
            .copied()
            .find(|&e| self.source(e).name() == name)
            .ok_or_else(|| Error::new(ErrorCode::UnknownName, format!("Unknown model `{name}`")))
    }
}

/// Parses `text` and returns the errors it finds, ordered by position, up to 1000: an
/// empty list when the text is valid. It reports what it can rather than every fault:
/// a line may stop being read at its first fault.
///
/// ```
/// let errors = meshbox::check("palette p\n  rr #ff0000\nvoxels\n");
/// assert_eq!(errors.len(), 2);
/// assert_eq!(errors[0].position.unwrap().line, 2);
/// ```
pub fn check(text: &str) -> Vec<Error> {
    check_with(text, &Limits::default())
}

/// Parses `text` within `limits` and returns the errors it finds, as [`check`] does.
pub fn check_with(text: &str, limits: &Limits) -> Vec<Error> {
    match text::parse(text, "", limits, None) {
        Ok(_) => Vec::new(),
        Err(errors) => errors,
    }
}

/// Parses `text` within `limits`, reading imports through `loader`, and returns the
/// errors it finds, as [`check`] does, ordered by file and position. An error in an
/// imported file names that file in [`Error::file`].
pub fn check_with_loader(
    text: &str,
    limits: &Limits,
    loader: &mut dyn FnMut(&str) -> Result<String>,
) -> Vec<Error> {
    match text::parse(text, "", limits, Some(loader)) {
        Ok(_) => Vec::new(),
        Err(errors) => errors,
    }
}

/// A node of a composed model's glb (#22), as [`Export::nodes`] lists them.
#[derive(Clone, Debug, PartialEq)]
pub struct GlbNode {
    /// Its path (#38): the model's name for the first node, then
    /// `MODEL/PART/SUBPART`, each part's name under its parent's path. A pivoted part
    /// that uses a model also has a node `MODEL/PART:rest` under its pivot node.
    pub name: String,
    /// The model the node stands for. The node draws that model's own mesh, without
    /// the models it uses and its pivoted shape parts, which are child nodes; when
    /// that mesh has no triangles, as for a model of uses only, the node has no mesh
    /// in the glb. A pivoted shape part's node draws that part alone and stands for
    /// the model whose part it is; a pivoted use's pivot node draws nothing and stands
    /// for the used model. For a `chunk=` terrain, the terrain: its own node has no
    /// mesh, and each chunk is a child node `NAME_cX_cZ` that draws that chunk.
    pub model: String,
    /// Where the node sits in its parent, a column-major 4×4 matrix in meters;
    /// `None` for the first node. A pivot node's is a translation to its pivot: the
    /// glb writes it as `translation`, so that an animation can turn the node about
    /// its pivot.
    pub matrix: Option<[f32; 16]>,
    /// Its parent's index in the list; `None` for the first node.
    pub parent: Option<usize>,
    /// The indices of its children in the list.
    pub children: Vec<usize>,
    /// For a part with `pivot=`, the pivot in the units of the model whose part it
    /// is: the part's place plus the offset written.
    pub pivot: Option<[f32; 3]>,
}

/// A document's models meshed and its palette texture encoded, ready to write.
///
/// ```
/// let document = meshbox::Document::parse(
///     "palette p\n  r #ff0000\nvoxels dot 1x1x1 palette=p\n  level 0\n    r\n",
/// )?;
/// let export = document.export()?;
/// for file in export.glb_files() {
///     let (name, bytes) = file?;
///     assert_eq!(name, "model-dot.glb");
///     assert_eq!(&bytes[..4], b"glTF");
/// }
/// # Ok::<(), meshbox::Error>(())
/// ```
#[derive(Clone, Debug)]
pub struct Export {
    /// Each model exported, by name.
    models: Vec<(String, Entry)>,
    /// What their glb trees are made from, each when its glb is written.
    graph: model::Graph,
    built: Built,
    png: Option<Vec<u8>>,
    /// The materials of the palettes' keys (#35), found by texel.
    looks: gltf::Looks,
    /// The document's clips, each written into the glb of its model.
    clips: Vec<Clip>,
}

impl Export {
    /// Each model's name and mesh, in the order exported: definition order for
    /// [`Document::export`], the order of the names for
    /// [`Document::export_models_with`].
    pub fn meshes(&self) -> impl Iterator<Item = (&str, &Mesh)> {
        self.models
            .iter()
            .map(|(n, e)| (n.as_str(), self.built.whole(*e)))
    }

    /// The palette texture as PNG, if the document has one.
    pub fn palette_png(&self) -> Option<&[u8]> {
        self.png.as_deref()
    }

    /// Each model as binary glTF, `model-NAME.glb`, in the order of
    /// [`Export::meshes`]. Each file is built when the iterator reaches it, so that
    /// writing them one by one keeps one in memory at a time.
    pub fn glb_files(&self) -> impl Iterator<Item = Result<(String, Vec<u8>)>> + '_ {
        self.models.iter().map(|model| {
            let bytes = self.write(model)?;
            Ok((format!("model-{}.glb", model.0), bytes))
        })
    }

    /// How many nodes [`Export::nodes`] lists for the model named `name`, counted
    /// without listing them: 0 for a model that neither uses another nor has pivoted
    /// parts, or a name not exported;
    /// one more than its chunks for a `chunk=` terrain.
    pub fn node_count(&self, name: &str) -> usize {
        self.models
            .iter()
            .find(|(n, _)| n == name)
            .map_or(0, |(_, e)| match self.built.chunks(*e) {
                Some(chunks) => 1 + chunks.len(),
                None => self.graph.node_count(*e),
            })
    }

    /// The chunks of the `chunk=` terrain named `name`, as its glb writes them: each
    /// chunk's node name, `NAME_cX_cZ`, and mesh, row by row from the back. The
    /// chunks hold the triangles of the terrain's whole mesh, each in the chunk of its
    /// centroid, at the same positions. Empty for any other model.
    pub fn chunks(&self, name: &str) -> Vec<(String, &Mesh)> {
        self.models
            .iter()
            .find(|(n, _)| n == name)
            .and_then(|(_, e)| self.built.chunks(*e))
            .map_or_else(Vec::new, |chunks| {
                chunks
                    .iter()
                    .map(|(at, mesh)| (chunk_name(name, *at), mesh))
                    .collect()
            })
    }

    /// The nodes of the glb of the model named `name`, its own node first, each with
    /// its parent's and the indices of its children in the list: one node for each part
    /// that uses a model or has a pivot, however deeply nested, two for a pivoted part
    /// that uses a model (see [`GlbNode`]). A `chunk=` terrain lists its own node,
    /// without a mesh, and a child node for each chunk. Empty for any other model, whose
    /// glb has one node, and for a name not exported.
    pub fn nodes(&self, name: &str) -> Vec<GlbNode> {
        let Some((_, e)) = self.models.iter().find(|(n, _)| n == name) else {
            return Vec::new();
        };
        if let Some(chunks) = self.built.chunks(*e) {
            let mut nodes = vec![GlbNode {
                name: name.to_owned(),
                model: name.to_owned(),
                matrix: None,
                parent: None,
                children: (1..=chunks.len()).collect(),
                pivot: None,
            }];
            nodes.extend(chunks.iter().map(|(at, _)| GlbNode {
                name: chunk_name(name, *at),
                model: name.to_owned(),
                matrix: None,
                parent: Some(0),
                children: Vec::new(),
                pivot: None,
            }));
            return nodes;
        }
        let Some(tree) = model::tree(&self.graph, *e) else {
            return Vec::new();
        };
        tree.nodes
            .iter()
            .map(|n| GlbNode {
                name: n.name.clone(),
                model: self.graph.name(tree.parts[n.part].1).to_owned(),
                matrix: n.parent.map(|_| n.local()),
                parent: n.parent,
                children: n.children.clone(),
                pivot: n.pivot,
            })
            .collect()
    }

    /// The model named `name` as binary glTF.
    pub fn glb(&self, name: &str) -> Result<Vec<u8>> {
        let model =
            self.models.iter().find(|(n, _)| n == name).ok_or_else(|| {
                Error::new(ErrorCode::UnknownName, format!("Unknown model `{name}`"))
            })?;
        self.write(model)
    }

    fn write(&self, (name, e): &(String, Entry)) -> Result<Vec<u8>> {
        let png = self.png.as_deref();
        if let Some(chunks) = self.built.chunks(*e) {
            // The terrain's node has no mesh; each chunk is a child with its own.
            let empty = Mesh::default();
            let names: Vec<String> = chunks.iter().map(|(at, _)| chunk_name(name, *at)).collect();
            let mut parts = vec![gltf::Part { name, mesh: &empty }];
            parts.extend(
                chunks
                    .iter()
                    .zip(&names)
                    .map(|((_, mesh), name)| gltf::Part { name, mesh }),
            );
            let mut nodes = vec![gltf::Node {
                name,
                part: 0,
                matrix: None,
                children: (1..parts.len()).collect(),
                trs: None,
                instances: None,
            }];
            nodes.extend((1..parts.len()).map(|i| gltf::Node {
                name: parts[i].name,
                part: i,
                matrix: None,
                children: Vec::new(),
                trs: None,
                instances: None,
            }));
            return gltf::glb_tree(&parts, &nodes, &[0], png, &[], &self.looks);
        }
        let Some(tree) = model::tree(&self.graph, *e) else {
            let mesh = self.built.whole(*e);
            return gltf::glb(&[gltf::Part { name, mesh }], png, &self.looks);
        };
        let empty = Mesh::default();
        let parts: Vec<gltf::Part> = tree
            .parts
            .iter()
            .map(|(name, e, piece)| gltf::Part {
                name,
                mesh: match piece {
                    MeshPart::Own => self.built.node_mesh(*e),
                    MeshPart::Pivoted(i) => self.built.piece(*e, *i),
                    MeshPart::Empty => &empty,
                },
            })
            .collect();
        let nodes: Vec<gltf::Node> = tree
            .nodes
            .iter()
            .map(|n| gltf::Node {
                name: &n.name,
                part: n.part,
                matrix: n.matrix,
                children: n.children.clone(),
                // A pivot is a translation alone, so that an animation can turn it.
                trs: n.translation.map(|translation| Instance {
                    translation,
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: 1.0,
                }),
                instances: None,
            })
            .collect();
        // The clips of the model, each an animation of the nodes it names.
        let animations: Vec<gltf::Animation> = self
            .clips
            .iter()
            .filter(|c| c.model == *name)
            .map(|c| {
                let index: Vec<Option<usize>> = c
                    .nodes
                    .iter()
                    .map(|cn| tree.nodes.iter().position(|n| n.name == cn.name))
                    .collect();
                gltf::Animation {
                    name: &c.name,
                    looping: c.looping,
                    tick_rate: c.tick_rate,
                    channels: c
                        .channels()
                        .into_iter()
                        .filter_map(|mut ch| {
                            // Each clip node is a pivot node of the tree, found by path.
                            ch.node = index[ch.node]?;
                            Some(ch)
                        })
                        .collect(),
                }
            })
            .collect();
        gltf::glb_tree(&parts, &nodes, &[0], png, &animations, &self.looks)
    }
}

/// Parses `text`, the contents of the file `name`, reading its imports through
/// `loader`, and returns the errors it finds, as [`check`] does. Imports resolve
/// against `name`'s directory, and a file that imports itself is a cycle.
pub fn check_file_with_loader(
    name: &str,
    text: &str,
    limits: &Limits,
    loader: &mut dyn FnMut(&str) -> Result<String>,
) -> Vec<Error> {
    match text::parse(text, name, limits, Some(loader)) {
        Ok(_) => Vec::new(),
        Err(errors) => errors,
    }
}

/// The name of a terrain's chunk node in its glb: `NAME_cX_cZ`.
fn chunk_name(terrain: &str, [x, z]: [u32; 2]) -> String {
    format!("{terrain}_c{x}_c{z}")
}
