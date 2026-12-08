# Changelog

## 0.6.0 (2026-12-08)

Materials and game-ready vertex data, and the API review before 1.0.

- Material properties per palette key (#35): a `material PALETTE` block, apart from
  the palette so that palette files shared with spritebox stay valid there, gives keys
  `emissive=STRENGTH` (0 to 1000), `cutout`, `unlit`, `metallic=`, `roughness=` and
  `double_sided`. A key the palette lacks, or a palette the file lacks, is
  `unknown_name`; a key given twice is `duplicate_name`. A palette `from=` another
  inherits its materials for the keys its own blocks leave out. `Material`,
  `Palette::material` and `Palette::materials`.
- The glb has one glTF material per distinct set of properties among a model's keys,
  for opaque and translucent triangles apart, each primitive drawing one material's
  triangles, all sampling the palette texture: `emissiveTexture` with
  `KHR_materials_emissive_strength` past 1, `alphaMode: MASK` at 0.5 for `cutout`,
  `KHR_materials_unlit` for `unlit`, and `doubleSided`. The extensions are listed in
  `extensionsUsed`, never required. Documents without `material` blocks give the same
  bytes as before.
- The preview draws `emissive` and `unlit` keys unshaded, and `cutout` keys opaque
  where their alpha is at least a half and not at all where it is less.
- Baked voxel ambient occlusion (#36): `ao=on` on a voxel model, a tree or a bush
  gives each face corner the classic occlusion level from its two side neighbors and
  its diagonal one, as `Mesh::ao` (0 to 1) and the glb attribute `_AO`. Faces
  merge only where the occlusion lets the rectangle stay exact, and quads split along
  their darker diagonal. The preview shades by it.
- A foliage wind weight (#36): `wind=W` on a tree's `leaves`, a bush or a
  primitive gives `Mesh::wind` and the glb attribute `_WIND`, 0 at the bottom of
  the swaying voxels or shape to `W` at their top. Composed models fill the
  attributes for parts without them. Models without `ao=` or `wind=` give the same
  bytes as before.
- `Mesh` has two new public fields, `ao` and `wind`.
- The showcase's cottage has lit, emissive windows; its voxel props, oak and shrub
  bake ambient occlusion; the oak's leaves are cutout cards with gaps and a wind
  weight, and the shrub sways a little (#37).
- An API review of the whole crate, `docs/api-review-0.6.md`, with the changes
  proposed before 1.0 as issues in the `1.0` milestone (#67 to #73) (#37).
- Known gap: importers built on the Rust `gltf` crate without its `extras` feature
  (Diamon's, for one) refuse the `_AO` and `_WIND` attributes, which are valid
  glTF; models without `ao=` or `wind=` import as before.

## 0.5.0 (2026-12-08)

Rigid animation: pivots, keyframe clips and preview strips.

- Pivots and the node hierarchy (#38): `pivot=x,y,z` on a named part, an offset
  from its place in the model's units, is the point it turns about. A pivoted part
  keeps a glb node of its own, written as a translation to the pivot so that an
  animation can turn it: a primitive's mesh is then written apart, around the pivot,
  and a used model gets a second node, `MODEL/PART:rest`, under the pivot's. Merged
  meshes are unchanged. `meshbox render --pivots` and `PreviewOptions::pivots` mark
  pivots with a cross.
- Breaking: glb nodes are named by path, `MODEL/PART/SUBPART`, not by the part's
  name alone. `GlbNode` gains `parent` and `pivot`, and `meshbox.json`'s nodes list
  `parent` and `pivot`. `PreviewOptions` gains `pivots` (a struct literal needs it, or
  `..PreviewOptions::default()`). `meshbox.json`'s `version` is 2.
- Notes for animating parts: a part without `pivot=` keeps a `matrix`, which glTF
  does not animate; a pivot turns along its parent model's axes.
- Keyframe clips (#33): `clip NAME model=MODEL [once|loop] [tick_rate=60]` with
  track lines `PART[/SUB] rotate_x|rotate_y|rotate_z|move|scale TICK:VALUE ...
  [ease=step|linear]` animates a model's pivoted parts in ticks. `Document::clips`,
  `Document::clip` and `Clip` (name, model, looping, tick rate, length, nodes,
  `local_tick`, `sample`), and `Document::sample(clip, tick)`, which gives each
  animated node's local transform (`Pose`) at a tick: a `loop` clip at its length is
  tick 0, a `once` clip stays on its last key. Each model's glb has a glTF animation
  per clip, `STEP` or `LINEAR`, keyed in seconds, with `loop` and `tick_rate` in
  `extras`; its quaternions come from the crate's own trigonometry, and a linear turn
  is keyed at least every 90 degrees (every tick for turns about several axes at
  once). Unknown parts, parts without `pivot=` and keys out of order are errors at
  their place, and so is a turn faster than 90 degrees a tick; keys are bounded (4096 a
  track, 256 tracks a clip, ticks up to 2^20, 2^20 glTF keys for a document's clips).
- Animation strips (#34): the preview ends with a row per clip of a model it draws,
  its model's 3/4 view at up to 8 ticks spread over the clip (or every
  `PreviewOptions::frame_step` ticks, `meshbox render --frame-step N`, at most 32
  frames), side by side in one box, each under its tick; a sheet's strips pose at
  most `max_triangles` triangles together, and one past that is its label alone.
  `Document::preview_clip` and `Document::preview_clip_with` draw one strip alone.
  `PreviewOptions` gains `frame_step` (a struct literal needs it, or
  `..PreviewOptions::default()`).
- The showcase gains a chest of primitives whose lid opens and a windmill whose sails
  turn, with their clips; its preview ends with their strips, and their glb files
  pass the Khronos glTF Validator without errors or warnings.

## 0.4.0 (2026-12-07)

Seeded generators and scattering.

- Seeded tree generator (#29): `tree NAME palette=P [seed=] [unit=]` with `trunk`
  (height, radius, taper, segments, key), `branch` (levels, count, angle, length,
  jitter, key) and `leaves` (`style=blob|cards`, size, keys shaded by height,
  `dither=bayer2|bayer4`) lines grows a voxel model from the crate's random stream
  (SplitMix64) and its own trigonometric series: the algorithm is pinned and
  documented in `src/generate/tree.rs`, so the same seed gives the same voxels on
  every platform and later 0.x version, and a change is noted here. `Document::generators`,
  `Document::generator` and `Generated` (seed, kind and branch tips); `Document::variants` grows the
  seeds `seed..seed + n` as models `NAME_sSEED` (at most `MAX_VARIANTS`, 256);
  `Document::preview_grid_with` draws models' 3/4 views in a grid; and
  `meshbox render --model NAME --variants N` writes the variants and their grid.
- Rock and bush generators (#30): the `rock` primitive (`size=`, `seed=`,
  `roughness=`, `facets=low|medium`, `keys=` shaded bottom, sides and top) is a
  displaced, subdivided icosahedron stretched to fill its size, flat-shaded and
  closed; `rock NAME palette=P ...` is a model of one. `bush NAME palette=P
  size=WxDxH keys=...` grows a voxel blob of seeded noise inside a low ellipsoid,
  shaded by height (`dither=`), standing on the ground, with seeded `flowers=` on `density` in 100 of its
  surface voxels. Both algorithms are pinned and documented in `src/generate/`, and
  both have variants (`Document::variants`, `render --variants`). `Generated::kind()` is
  `"tree"`, `"bush"` or `"rock"`.
- Scattering over terrain (#31): `scatter NAME on=TERRAIN [seed=] [instancing=gpu|nodes]`
  with `place MODEL spacing= density=` lines (`slope<D`, `height=LOW..HIGH`,
  `avoid=K,...`, `near=MODEL:DIST`, `variants=N`, `rotate=random`, `scale=LOW..HIGH`
  and a `mask` block) places seeded instances by dart throwing (a Poisson disk), each
  on the terrain's mesh. The algorithm is pinned in `src/scatter.rs`. `Document::scatters`,
  `Document::scatter`, `Scatter`, `InstanceGroup`, `Instance` and `Instancing`;
  `Document::scatter_glb` writes each mesh once and its instances with
  `EXT_mesh_gpu_instancing` (or as plain nodes with `instancing=nodes`).
  `meshbox render` writes `scatter-NAME.glb` and a `scatters` list in `meshbox.json`.
  A document's scatters throw at most 2^24 darts, place at most 262144 instances and
  make at most 2^28 distance tests.
- Scene previews (#32): `Document::preview_scatter` and `preview_scatter_with` draw a
  scatter's terrain with every instance on it in a 3/4 view, its triangles within
  `max_triangles`; `Document::preview` and `meshbox render` (without `--model`) end
  the sheet with a scene per scatter; a scene whose instances are over
  `max_triangles` draws its terrain alone there, and says so.
- The showcase grows an oak, a shrub and a boulder from seeds and scatters their
  variants over the meadow, off the path and out of the pond; the README gains a
  section on seeds and the stability promise.

## 0.3.0 (2026-12-05)

Terrain from heightmaps.

- Heightmap terrain (#24): `terrain NAME WxD palette=P [cell=] [step=] [style=] [skirt=] [key=]`
  with a `heights` grid of one character a corner (`0`-`9`, then `a`-`z`, times
  `step=` meters) and a `paint` grid of one key a cell. `style=smooth` (smooth
  normals from the slopes), `flat` (a normal a triangle) or `terraced` (a flat top at
  each cell's highest corner, with walls where neighbors differ); cells split along
  their shorter diagonal, the back left one on a tie. `skirt=` closes the sides. A
  terrain is a model for names, export, preview and `meshbox.json`, centered at height
  0; no model uses or derives from one. `Document::terrains`, `Document::terrain`,
  `Terrain` and `TerrainStyle`.
- Procedural heights (#25): `noise cell= range=LOW..HIGH [octaves=] [roughness=] [seed=]`,
  seeded value noise of the crate's own (SplitMix64 and a smoothstep blend, pinned by
  a committed fixture: changing them is a breaking change noted here), and the edits
  `raise`, `lower` (smoothstep bumps), `flatten` and `set`, applied in order with the
  `heights` grid, which adds where it is written. A 256 by 256 terrain builds in well
  under 200 ms in release.
  Terrain edits walk at most 16 times `max_terrain_vertices` corners in a document
  (#27), octaves counted.
- Terrain painting (#26): `rule key=K` by `slope>D`, `slope<D`, `height>H` and
  `height<H`; `path key=K width=W points=X,Z ...`; `water level=H key=K`, a flat
  square over each cell below the level, last in the mesh (`Mesh::water_indices`)
  with a glb material of its own, `water`; and `borders dither=bayer2|bayer4`, cells
  at a border split into squares colored by an ordered dither. `Terrain::water`,
  `Terrain::dither` and `Terrain::is_under_water`. `meshbox.json` lists the `water`
  material.
- Terrain chunks and heights for physics (#27): `chunk=N` splits a terrain's glb into
  `N` by `N`-cell chunks, each a child node `NAME_cX_cZ` with its own mesh, the
  triangles of the whole mesh unchanged so that neighbors share edge positions and
  normals exactly (`Export::chunks`; a chunked terrain lists its nodes in
  `meshbox.json`). `Document::terrain_heights` returns a `HeightGrid` with the axes
  and scale of Rapier's `HeightField` (row-major; Rapier's matrix is column-major), and `meshbox render` writes it as
  `terrain-NAME.heights` (little-endian `f32`), with a `heights` header in
  `meshbox.json` (`null` for other models). `Limits` gain `max_terrain_side`
  (default 1024) and `max_terrain_vertices` (default 4 Mi): terrain sides, corners
  and the bound on edits and painting now count against these rather than
  `max_voxel_side` and `max_voxels`.
  Breaking: a `Limits` written field by field without `..Limits::default()` must
  name the two new fields.
- Showcase and release (#28): the showcase gains a 64 by 64 meadow with noise hills,
  a plot flattened for the cottage, a path, a pond and dithered borders, exported in
  16-cell chunks. Its new palette adds a row to the shared palette texture, so every
  showcase mesh changes its UVs and golden hash, and the committed preview is
  redrawn.

## 0.2.0 (2026-12-01)

Primitives, composition and derived models.

- Low-poly primitives (#18): `model NAME palette=P [unit=U] [origin=x,y,z]` with one
  primitive per line: `box`, `wedge` (a ramp), `prism` (a gable roof), `cylinder` and
  `cone` with 3 to 64 `segments`, a latitude and longitude `sphere`, and a one-sided
  `plane`, placed with `at=`. `key=` colors a shape and `top=`, `bottom=`, `sides=`
  (and `front=`, `back=`, `left=`, `right=` where a shape has them) key its face
  groups apart. Flat normals, faces in a fixed order, every shape but the plane
  closed, and angles from a series of the crate's own rather than the platform's
  `sin` and `cos`, so that meshes are byte-identical everywhere. Models of
  primitives mesh, export to glb and preview with voxel models, in definition order,
  and share their names: `Document::shape_models`, `Document::shape_model`,
  `Document::model_names` and `ShapeModel`. In `meshbox.json`, their `size` is
  `null`. The showcase gains a well made of every primitive.
- Composed models (#19): a model's lines are parts, named with `part NAME` or not: a
  primitive, or another model of either kind with `use=NAME at=x,y,z`, which keeps
  its own unit. `rotate=x,y,z` turns a part by whole degrees about X, then Y, then Z
  (quarter turns exact), `scale=` scales it, and `mirror x|y|z part=A as=B` adds a
  reflected copy with its faces still facing out. A model's mesh merges the models it
  uses; its glb writes each used model's mesh once, with a child node and a matrix
  per use. Cycles are `Cycle`, nesting is bounded by `max_nesting`, and a glb has at
  most 65536 nodes. `ShapeModel::use_count`, and `ShapeModel::bounds` counts the
  models used.
- Derived models (#20): `model NAME = SOURCE:modifier:...`, or `voxels NAME = ...`
  for a voxel source, applies modifiers from left to right. Every model takes
  `flip_x|y|z`, `rotate_x|y|z(90|180|270)` about its origin, `scale(n)` of its unit,
  `offset(x,y,z)`, `recolor(PALETTE)` and `swap(a,b)`; voxel models also take
  `hollow`, `pad(n)`, `crop` and `outline(KEY)`. Derivations and `use=` share one
  graph: cycles are `Cycle`, depth is bounded by `max_nesting`, and derived voxels
  count toward `max_voxels`.
- Grids (#21): `grid NAME WxH [palette=P]`, rows of keys as a one-layer spritebox
  sprite. `grid:NAME:extrude(D)` stands it up as a voxel model `D` deep, facing +Z;
  `grid:NAME:lathe(N)` turns it as a profile about its left column into rings of
  `N` sides, each colored by its row's outermost cell. Either may go on with
  modifiers. The showcase gains a fence and a barrel.
- Mesh cleanup (#22): vertices of equal position, normal and UV are welded in the
  mesh of a model of primitives, the first kept; voxel meshes keep four vertices a
  rectangle, which keeps meshing 64 cubed fast.
  `normals=smooth` on a model or a primitive averages, at each corner, the normals of
  a shape's faces of one key meeting under `crease=` degrees (default 45). The vertex
  limit stops meshing as the triangle limit does. `meshbox.json` gains each model's
  glb `materials` and, for a composed model, its glb `nodes`, documented in
  `docs/meshbox-json.md` and checked against it by a test; `Export::nodes` and
  `GlbNode` give the same in Rust.
- Review before the release: grids count toward `max_voxels`, and a model may still
  be named `grid`; a refused voxel model takes nothing from the budget; a lathe
  leaves out the caps its next ring covers, and its pivot is the axis's foot; an
  extruded grid is not copied; a face whose first corners round onto a line keeps
  its normal from all its edges, and a merged mesh drops triangles a scale collapses;
  a model whose box leaves `f32` is `LimitExceeded`; previews count a composed
  model's triangles before keeping any; merged meshes are reserved fallibly; joins at
  the crease are smooth within rounding, and a model's `crease=` needs smooth normals
  somewhere; `meshbox.json` lists at most 262144 nodes, `Export::node_count` counts
  them; the package ships `docs/*.md`.
  A second pass: a grid may take a modifier's name; fan and merged triangles
  without area are left out; a model whose place in meters leaves `f32` is refused;
  voxel models and grids count toward the budget only once made; a model made on
  the way counts while the next is made from it; a zero crease smooths only equal
  normals; the lathe's joins of two radii are documented.
  A third: models and grids refused for their keys take nothing from the budget;
  triangles without area are found without underflow, in meshes and previews;
  a zero crease joins only equal normals; a derivation refused for its size gives
  back its parts.
  A fourth: models and grids whose levels or rows have errors are never made, so
  they take nothing from the budget; collapse tests run in `f64`; only fan
  triangles with area count toward the triangle limit.
  A fifth: a primitive writes exactly the fan triangles it counts, those with area in
  meters, in its mesh and its preview; past the voxel budget, a document that
  already has an error is not told so again, and the model, not made, still has its
  keys checked.
- Review of #45 to #47: sizes are 1/64 to 65536 units and scales 1/1024 to 1024;
  faces collapsed to no area are left out, and normals keep their direction however
  short or long a face's cross product is. Round shapes' bounds and default origins
  follow their corners. An unknown key is reported once, and keys of groups a shape
  does not have are not needed. Shapes whose keys are all fully transparent make
  nothing, and the vertex limit stops meshing as the triangle limit does. Nested
  scales past `f32` are `LimitExceeded` in a mesh and safe in a preview; previews
  count a composed model's triangles before moving any, and drop each used model's
  once its last user has them. Exports make each glb's node tree when they write it,
  and `Document::glb` holds the limits to the meshes it writes. Mirrored copies keep
  their line's place. Derived voxel models copy their source only to change it in
  place, within the budget, and a refused model takes nothing from it; turns keep the
  origin in bounds, and malformed numbers are reported where written.

## 0.1.0 (2026-11-27)

The first release: voxel models from text to glTF and a preview sheet.

- Crate skeleton: `Error`, `ErrorCode`, `Position` and `Limits`, a `meshbox` binary,
  and CI for Linux, macOS, Windows, WebAssembly and the minimum Rust version, with a
  check that meshbox has no dependencies.
- The text format: definitions at column 1, blocks indented with spaces, `;`
  comments, `key=value` options, `WxDxH` sizes and `x,y,z` vectors. `Document::parse`
  returns the first error and `check` the errors it finds, up to 1000, ordered by
  position, each with a stable code and, when it has a place, a 1-based line and
  column.
- `palette` with spritebox's syntax, `from=`, `ramp` lines and `lint=`
  included: a file of palettes is valid in both crates, with names of at most 128
  characters and no byte order mark (which meshbox skips and spritebox does not).
  `Document::palette_texture` puts every palette in one RGBA8 image, one row per
  palette and one texel per key, with a UV per key at the texel's center (`None` when
  no palette has a key).
- `voxels NAME WxDxH palette=P [origin=x,y,z] [unit=U]` with `level N` blocks:
  rows from the back (-Z) to the front (+Z), columns along +X, levels up +Y.
- A PNG encoder of the crate's own: indexed (1 to 8 bits, with `tRNS` when a color
  is not opaque) for up to 256 colors and RGBA8 otherwise, with no metadata chunks.
- Greedy meshing: `Document::mesh` gives a `Mesh` of positions, normals, UVs and
  `u32` indices, counter-clockwise, opaque triangles first and translucent ones after
  them (`Mesh::opaque_indices`, `Mesh::translucent_indices`). Faces between two
  opaque voxels, or two voxels of one translucent key, are dropped, and faces of one
  key and direction in a plane are merged into rectangles, in a fixed order, so the
  same text gives the same bytes on every platform. `Mesh::stats` and `Mesh::bounds`.
- Binary glTF: `Document::glb`, and `Document::export` with `Export::glb_files`,
  give a file per model, as bytes, with one scene and one node at its origin and,
  when the model has faces, the palette texture embedded as PNG with nearest sampling
  and clamped edges, an opaque material for opaque keys and a blended one for
  translucent keys.
- `examples/embedded.rs`: glb files from text compiled into the program.
- Preview sheets: `Document::preview` draws each model from the front, the right, the
  top and a 3/4 view, with its name and size above, using a fixed-point CPU
  rasterizer with a depth buffer, flat shading from one light and blended
  translucent faces. The top view has optional grid lines at voxel boundaries, and
  the labels use a built-in 5×7 pixel font. The same document gives the same pixels
  on every platform.
- Imports: `import NAME` (or `import "NAME"`) brings in another file's definitions,
  read through the caller's loader with `Document::parse_with_loader` and
  `check_with_loader`, or `Document::parse_file_with_loader` and
  `check_file_with_loader` for text with a name of its own; nothing touches the file
  system unless the loader does. Names resolve against the importing file's
  directory unless rooted (`/`, a drive or a share), the same on every platform;
  cycles are `cycle`, depth past `max_nesting` or 256 (counted where a file is first
  reached) is `limit_exceeded`, and an error in an imported file names it.
  `Document::export_models_with` and `preview_models_with` take a subset of the
  models.
- The `meshbox` command: `check <file> [--json]` and
  `render <file> --out <dir> [--scale <n>] [--model <name>] [--json]`, which writes
  `model-NAME.glb` per model, `palette.png`, `preview.png` and `meshbox.json`, and
  nothing when the file has errors or an output does not fit. `-` reads standard
  input. Exit statuses: 0 success, 1 errors in the file or in what is asked of it, 2
  bad usage or an unsafe output (a symbolic link, or an input it would replace), 3 I/O
  errors.
- The README in full, `examples/showcase.meshbox` (a toadstool, a treasure chest and a
  fence post sharing one palette) and its preview in `docs/showcase-preview.png`; a
  test keeps the README's examples valid and the committed preview current.
