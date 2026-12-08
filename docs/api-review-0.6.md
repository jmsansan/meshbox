# API review before 1.0 (0.6)

The whole public surface of meshbox 0.6.0, item by item: its name, its place, whether
it can stay as it is through 1.x, and what should change before 1.0. Each change is
an issue in the [`1.0` milestone](https://github.com/jmsansan/meshbox/milestone/7).

The crate's shape is sound: zero dependencies, `#![forbid(unsafe_code)]`, every item
documented (`#![warn(missing_docs)]`), every error a stable `ErrorCode` (with a
position wherever the text has one), and one entry type (`Document`) from which everything else is borrowed.
The text format and the CLI's JSON are the parts people depend on most, and both are
additive by design. Most of what follows tidies the Rust API around them.

## Summary of proposals

| # | Change | Kind | Issue |
| --- | --- | --- | --- |
| 1 | A `Parser` builder for limits and loaders; `Document` keeps its `Limits`; no `_with` twins | Breaking, deprecations first | [#67](https://github.com/jmsansan/meshbox/issues/67) |
| 2 | `#[non_exhaustive]` option and output structs; setters on `Limits` and `PreviewOptions` | Breaking | [#68](https://github.com/jmsansan/meshbox/issues/68) |
| 3 | `voxel_models()`, a `Document::item` enum, palettes by name instead of `palette_index` | Breaking, deprecations first | [#69](https://github.com/jmsansan/meshbox/issues/69) |
| 4 | `Generated::kind` as an enum | Breaking | [#70](https://github.com/jmsansan/meshbox/issues/70) |
| 5 | `Image::to_png`; the `png` module private | Breaking, deprecation first | [#71](https://github.com/jmsansan/meshbox/issues/71) |
| 6 | Mesh custom attributes as one list (`_AO`, `_WIND`, …) | Breaking | [#72](https://github.com/jmsansan/meshbox/issues/72) |
| 7 | The 1.x stability promise: text format, seeds, bytes, error codes, JSON | Documentation and tests | [#73](https://github.com/jmsansan/meshbox/issues/73) |

## Entry points

| Item | Verdict |
| --- | --- |
| `Document::parse(text)` | Keep. The one call most users need. |
| `Document::parse_with(text, &Limits)` | Replace by the `Parser` builder (#67). |
| `Document::parse_with_loader(text, loader)`, `Document::parse_file_with_loader(path, loader)` | Replace by `Parser::new().loader(f).parse(text)` and `.parse_file(path)` (#67). |
| `check`, `check_with`, `check_with_loader`, `check_file_with_loader` (free functions) | Replace by `Parser::check` (#67). Four free functions for one idea, each a twin of a `parse` method. |
| `MAX_VARIANTS` (crate root) | Move into `Limits` as `max_variants` (#67). A limit like the others, but the only one that is a constant. |

Every output method has a `_with(…, &Limits)` twin: `mesh`/`mesh_with`, `glb`/`glb_with`,
`export`/`export_with`/`export_models_with`, `preview`/`preview_with`,
`preview_clip`/`preview_clip_with`, `preview_scatter`/`preview_scatter_with`,
`preview_models_with`, `preview_grid_with`, `variants`/`variants_with`,
`scatter_glb`/`scatter_glb_with`, `palette_texture`/`palette_texture_with`, and
`Image::new`/`Image::new_with` outside `Document`. That is
about half of `Document`'s 42 methods. A document parsed with limits almost always wants
the same limits for its output, so the `Document` should keep them (#67).

## Document

| Item | Verdict |
| --- | --- |
| `palettes()`, `palette(name)` | Keep. |
| `models()`, `model(name)` | Rename to `voxel_models()`/`voxel_model(name)` (#69): `mesh(name)` and `model_names()` take every kind, so "models" reads as all of them. |
| `shape_models()`, `shape_model(name)`, `terrains()`, `terrain(name)` | Keep, plus `Document::item(name)` returning one enum over the kinds (#69). |
| `generators()`, `generator(name)` | Keep. |
| `scatters()`, `scatter(name)`, `clips()`, `clip(name)` | Keep. |
| `model_names()` | Keep: every name `mesh` accepts, in file order. |
| `mesh`, `glb`, `export`, `export_models_with` | Keep (without the `_with` twins, #67). |
| `preview`, `preview_clip`, `preview_scatter`, `preview_models_with`, `preview_grid_with` | Keep. `preview_models_with` and `preview_grid_with` become `preview_models` and `preview_grid` once limits live in the document. |
| `sample(clip, tick)` | Keep. A shortcut for `clip(name)?.sample(tick)` with an error for an unknown name; worth its place in a game loop. |
| `variants(name, n)` | Keep. |
| `terrain_heights(name)` | Keep; the same as `terrain(name).map(Terrain::height_grid)`, kept for discoverability next to `mesh`. |
| `scatter_glb(name)` | Keep. |
| `palette_texture()` | Keep. |

## Export

`Export` is what a game loads from: `meshes()`, `palette_png()`, `glb_files()`,
`glb(name)`, `node_count(name)`, `nodes(name)` and `chunks(name)`. All stay. `GlbNode`'s
struct becomes `#[non_exhaustive]` (#68) so that later glTF features (skins,
morph targets, lights) can add fields.

## Plain data

Options and outputs are structs with public fields. That reads well and needs no
accessors, but in 0.6 itself adding `Mesh::ao` and `Mesh::wind` would have been a
breaking change had `Mesh` been constructible outside the crate. After 1.0 every new
limit, preview option or output field would need a major version.

| Type | Today | Before 1.0 |
| --- | --- | --- |
| `Limits` | public fields, `Default` | `#[non_exhaustive]`, chainable setters (#68) |
| `PreviewOptions` | public fields, `Default` | `#[non_exhaustive]`, chainable setters (#68) |
| `Mesh` | public fields and two private ones | `#[non_exhaustive]`; custom attributes as a list (#72) |
| `MeshStats`, `Bounds`, `GlbNode`, `Instance`, `HeightGrid` | public fields | `#[non_exhaustive]` (#68) |
| `Error` | public `code`, `message`, `position`, `file` | `#[non_exhaustive]` (#68), built with `Error::new` and `Error::at`; `message` is not stable, match on `code` |
| `Pose` | `#[non_exhaustive]` | Keep. |
| `Color` | public `r`, `g`, `b`, `a` | Keep: a color will never grow a field. |
| `Position` | public `line`, `column` | Keep. |

## Palettes

`Palette` (`name`, `keys`, `ramps`, `color(key)`, `material(key)`, `materials`):
keep. Keys are `char`s as in the text, colors `Color`, ramps their names and keys
in order. `PaletteTexture` (`image`, `uv(palette, key)`): keep; it is what a
renderer samples, and `uv` takes names, as the rest of the API should (#69).

## Models and names

`VoxelModel`, `ShapeModel` and `Terrain` are read-only views with accessors (`name`,
`size`, `origin`, `unit`, `voxel`, `solid_count`, `ao`, `bounds`, `height`, `key`, …):
keep. Their `palette_index()` returns an index into `Document::palettes()` while
scatters and clips name their models; names are the format's way of referring to
things, so `palette()` should return the palette's name (#69). `ShapeModel::bounds()`
returns a `([f32; 3], [f32; 3])` tuple where `Mesh::bounds()` returns
`Option<Bounds>`; it should return `Bounds` too (#69).

## Generators

`Generated` gives a generator's `name`, `seed`, `kind` and `tips`. `kind()` is a
`&'static str` (`"tree"`, `"bush"`, `"rock"`): an enum like `TerrainStyle` and
`Instancing`, with `as_str` for the JSON, fits the rest of the API (#70).

## Meshes

`Mesh`'s geometry fields (`positions`, `normals`, `uvs`, `indices`) and its
methods `stats` (`MeshStats`: vertices, triangles, and the triangles before greedy
meshing), `bounds` (`Option<Bounds>`, `None` when empty), `opaque_indices`,
`translucent_indices`, `water_indices` and `to_bytes`: keep. The index ranges are
the API; `translucent_start` as a public field duplicates them (#72).

## Materials, AO and wind (new in 0.6)

`Material` has private fields and getters (`emissive`, `cutout`, `unlit`, `metallic`,
`roughness`, `double_sided`): new properties can be added without a break. Keep.
`Palette::material(key)` and `Palette::materials()` keep.

`Mesh::ao` and `Mesh::wind` are two `Vec<f32>` fields, empty when absent. A third
attribute (vertex colors, a second UV set) would add a third field. One list of
custom attributes named as in the glb (`_AO`, `_WIND`) scales better (#72).
`VoxelModel::ao()` keeps; wind stays internal until a game needs to read it from the
model rather than the mesh.

## Animation

`Clip` (`name`, `model`, `looping`, `tick_rate`, `length`, `nodes`, `local_tick`,
`sample`), `Pose`, `Property` and `Ease` (all `#[non_exhaustive]`; `Property::name` gives the
format's name): keep. Ticks as
`u64` and quaternions as `[f32; 4]` match the glTF output and Diamon's fixed tick.

## Scatter and terrain

`Scatter` (`name`, `terrain`, `instancing`, `groups`, `instance_count`),
`InstanceGroup` (`model`, `source`, `seed`, `instances`), `Instance`, `Instancing`,
`Terrain`, `TerrainStyle` and `HeightGrid`: keep, with `#[non_exhaustive]` on `Instance` and `HeightGrid` (#68).
`HeightGrid::to_bytes` and `Mesh::to_bytes` are documented as hashing aids, not file
formats.

## Images

`Image` (`new`, `new_with`, `width`, `height`, `pixels`, `pixel`, `set_pixel`,
`fill_rect`): keep, `new_with` folded into #67. `Color` (`r`, `g`, `b`, `a`; `rgb`,
`rgba`, `to_array`, `is_opaque`; `TRANSPARENT`, `BLACK`, `WHITE`; `FromStr` and
`Display` as `#rrggbb[aa]`): keep. `Limits::check_image(width, height)` is the check
`Image::new_with` uses, public for callers that allocate their own images: keep. `meshbox::png` is the only public module
(`png::encode`, `png::write_file`); `Image::to_png()` puts the encoder where users look,
and writing a file is `std::fs::write` (#71).

## Errors

`ErrorCode` is `#[non_exhaustive]` with a stable `as_str` shared with spritebox, and
`ErrorCode::ALL` lists the codes: keep. `Error::new` and `Error::at` are public so
that loaders can return positioned errors, and `Position::new` with them: keep. `Result<T>` alias: keep.

## What is unstable today

- Mesh bytes and preview pixels: pinned by golden hashes and kept within 0.x where
  possible, but meshing and the rasterizer may improve. #73 decides that 1.x promises
  geometry, not bytes.
- Generator seeds: pinned "in every later 0.x version"; #73 extends the promise to
  1.x.
- The text format: additive since 0.1; #73 writes the rule down and reserves an
  optional `meshbox 1` first line.
- The custom vertex attributes `_AO` and `_WIND`: their names and meaning stay; their
  Rust accessors change with #72.

## Not changing

- Zero dependencies and `forbid(unsafe_code)`.
- The MSRV, 1.85, raised only in a minor release and noted in the CHANGELOG.
- `Document` as the single entry point that owns everything.
- The CLI's commands and JSON schema (`docs/meshbox-json.md`).
