# meshbox

[![crates.io](https://img.shields.io/crates/v/meshbox.svg)](https://crates.io/crates/meshbox)
[![docs.rs](https://docs.rs/meshbox/badge.svg)](https://docs.rs/meshbox)
[![CI](https://github.com/jmsansan/meshbox/actions/workflows/ci.yml/badge.svg)](https://github.com/jmsansan/meshbox/actions/workflows/ci.yml)
[![MSRV 1.85](https://img.shields.io/badge/rust-1.85%2B-blue.svg)](#install)
[![License: MIT](https://img.shields.io/badge/license-MIT-green.svg)](LICENSE)

**Low-poly and voxel 3D models from plain text, in safe Rust.** Write a model as
stacked grids of palette keys, and meshbox meshes it, exports binary glTF (`.glb`)
that engines and Blender open, and renders a preview sheet from four views.

meshbox is to 3D what [spritebox](https://github.com/jmsansan/spritebox) is to pixel
art, and it is designed first for **AI-assisted authoring**: an assistant cannot model
with a mouse, but it can write precise text, render it, look at the preview and
correct the text. Every diagnostic has a stable code, and a line and column when it
concerns a place in the text, and the same text gives the same bytes on every
platform.

**meshbox has zero dependencies.** It uses nothing but the Rust standard library: it
has its own PNG encoder, JSON and glTF writers, and software rasterizer, and it builds
for `wasm32-unknown-unknown`.

![The showcase: a toadstool, a treasure chest, a fence post, a well, a fence, a barrel, a cottage, a frosty chest, a chest with a hinged lid, a windmill, a meadow, an oak, a shrub and a boulder, each from the front, the right, the top and a 3/4 view, then the meadow with its forest of oaks, shrubs and boulders, then strips of the chest opening and the windmill turning](docs/showcase-preview.png)

The [showcase](examples/showcase.meshbox): props for a small forest game, the ground they stand on and
its forest, as `meshbox render` draws them. Three are voxels; the well and the cottage are made of
primitives, the cottage's two lit windows an emissive key, the second a mirrored copy
of the first; the fence is a
grid stood up and the barrel a grid turned on a lathe; the frosty chest is the chest
recolored into a palette derived from the first. The meadow is a 64 by 64 terrain:
seeded noise hills, a plot flattened for the cottage, a sand path up to it, a pond
in a hollow, dithered borders between its keys, and a glb in 16-cell chunks with
its heights for a physics engine. The voxel props bake ambient occlusion into their
corners. The oak, the shrub and the boulder are grown from seeds, the oak's leaves
crossed cards cut out with gaps and weighted for the wind, the shrub swaying a little, and a scatter places four oak variants, three shrub variants and turned,
scaled boulders over the meadow, off the path and out of the pond: the row after the
models is
that scene, and `scatter-forest.glb` draws it as GPU instances, each mesh once. A
chest of primitives swings its lid open on a pivot at its back edge, and a windmill's sails
turn on theirs: two clips, exported as glTF animations, drawn in the last two rows as
strips of frames.

## Capabilities

| Capability | Status |
| --- | --- |
| Text format with exact diagnostics (line, column, stable code) | Available |
| Palettes with spritebox's syntax, shared palette texture | Available |
| Voxel models from stacked grids | Available |
| Greedy meshing to a deterministic mesh | Available |
| Binary glTF (`.glb`) export | Available |
| Four-view preview sheet (PNG), and a scene view of each scatter | Available |
| Imports through a loader, in memory and in WebAssembly | Available |
| Command-line tool: `check` and `render` | Available |
| Low-poly primitives with per-face keys | Available |
| Composed models: parts, turns, mirrors and reuse | Available |
| Derived models and modifiers | Available |
| Solids from 2D grids: extrude and lathe | Available |
| Heightmap terrain from a text grid: smooth, flat or terraced | Available |
| Procedural heights: seeded noise and edits | Available |
| Terrain painting: rules, paths, water and dithered borders | Available |
| Terrain chunks and heights for physics | Available |
| Seeded tree generator with variants | Available |
| Seeded rock and bush generators | Available |
| Scattering over terrain as instances | Available |
| Rigid animation with pivots and clips, glTF animation and preview strips | Available |
| Material properties per key: emissive, cutout, unlit, metallic, roughness | Available |
| Baked voxel ambient occlusion and a foliage wind weight | Available |

## Install

```text
cargo add meshbox             # the library
cargo install meshbox         # the `meshbox` command
```

meshbox needs Rust 1.85 or later. Its public API is reviewed for 1.0 in
[docs/api-review-0.6.md](docs/api-review-0.6.md).

## Example

```rust
use meshbox::{Document, PreviewOptions};

fn main() -> Result<(), meshbox::Error> {
    let text = "\
palette crate
  w #94643a
  k #3b2417

voxels box 2x2x2 palette=crate
  level 0
    kk
    kk
  level 1
    ww
    ww
";
    let document = Document::parse(text)?;
    let glb = document.glb("box")?;
    assert_eq!(&glb[..4], b"glTF");
    let preview = document.preview(&PreviewOptions::default())?;
    assert!(preview.width() > 0);
    Ok(())
}
```

## The text format

A file is a list of definitions. Each starts at the first column with a directive and
a name; the lines under it are indented with spaces, the same amount for the whole
block, and nested blocks indent further. Tabs in indentation are an error. `;` starts
a comment to the end of the line, and blank lines are ignored. Names use ASCII
letters, digits, `_` and `-`, at most 128 characters.

Options are `key=value` after the name. Numbers are decimal; sizes are `WxDxH` for
models; vectors are `x,y,z`.

### Palettes

```meshbox
palette forest
  .  transparent
  t  #8b5a2b   ; trunk
  l  #4f8a3a
  g  #a0d8ff80 ; glass: #rrggbbaa is translucent

palette autumn from=forest
  l  #c8782a
```

A palette maps one-character keys to `#rrggbb`, `#rrggbbaa` or `transparent`.
`from=` copies another palette's keys, then replaces or adds its own. The syntax is
spritebox's, `ramp` lines and `lint=` included, so **a file holding only palettes
is valid in both crates** (names here are at most 128 characters, and spritebox wants
UTF-8 without a byte order mark, which meshbox skips), and a game's 2D and 3D art can
share one palette file. meshbox reads nothing else of spritebox's: a `sprite` in a
meshbox file is an error that names it.

`.` is empty space in a model whatever the palette says, and so is a fully
transparent key.

### Materials

```meshbox
palette house
  w  #c8a070
  y  #ffd27a
  l  #3f7a3a
  m  #9aa0a8

material house
  y  emissive=2.0     ; lit window
  l  cutout           ; leaf cards
  m  metallic=1 roughness=0.4
```

A `material PALETTE` block gives some of a palette's keys what a renderer needs beyond
their color, one `KEY PROPERTY...` line a key:

| Property | Meaning | In the glb |
| --- | --- | --- |
| `emissive=STRENGTH` | Glows with its own color, 0 to 1000 times | `emissiveTexture` (the palette texture) and `emissiveFactor` up to 1; past 1, `KHR_materials_emissive_strength` |
| `cutout` | Its alpha is a mask at 0.5: drawn whole or not at all | `alphaMode: MASK`, `alphaCutoff: 0.5` |
| `unlit` | Drawn with its color, without lighting | `KHR_materials_unlit` |
| `metallic=` | 0 to 1 (0 when not given) | `metallicFactor` |
| `roughness=` | 0 to 1 (1 when not given) | `roughnessFactor` |
| `double_sided` | Both sides of its faces are drawn | `doubleSided` |

Material blocks live apart from `palette` blocks so that a palette file stays valid
in spritebox: keep them in the meshbox file that imports it. A key the palette does
not have is `unknown_name`, and so is a palette the file does not have; a key given a
material twice is `duplicate_name`. A palette `from=` another has the other's
materials for the keys it has, unless its own blocks give them. Keys without a
material draw as before.

The glb has one glTF material for each distinct set of properties among the keys a
model draws, for its opaque and its translucent triangles apart, all sampling the
palette texture, and each primitive draws the triangles of one material. Those
extensions are used, never required, so a viewer without them still draws the model.
A viewer that follows `KHR_materials_unlit` ignores emission, so `unlit` with
`emissive=` draws as `unlit`; `emissive=0` is no glow at all. Translucent keys of
different materials are separate primitives, so their blending order between
primitives is the renderer's.
The preview draws `emissive` and `unlit` keys with their own color whatever the
light, and a `cutout` key opaque where its alpha is at least a half and not at all
where it is less. A terrain's water keeps its own material.

### Voxel models

```meshbox
palette p
  t #8b5a2b
  r #c0392b
  w #f4f4f4

voxels mushroom 5x4x3 palette=p origin=2.5,0,2 unit=1/16
  level 0
    .....
    ..t..
    .....
    .....
  level 2
    rrrrr
    rwrrr
    rrrrr
    rrrrw
```

`voxels NAME WxDxH palette=P` is a box `W` voxels wide (along +X), `D` deep (along
+Z) and `H` high (along +Y). Each `level N` block is one horizontal slice, from the
ground (`level 0`) up. Its rows run from the back (-Z, the top of the text, as north
on a map) to the front (+Z), and its columns from -X to +X: this is what the
preview's top view shows, so text and picture match. A missing level is empty.

- `origin=x,y,z` is the model's pivot in voxels, from the corner at the back, left
  and bottom (default: the center of the bottom face, the model's feet). Each
  coordinate is within ±65536.
- `unit=` is the side of a voxel in meters, as a decimal or a fraction (default
  `1/16`, the 16-pixels-per-meter scale of Diamon's sprites).
- `ao=on` bakes [ambient occlusion](#ambient-occlusion-and-wind) into the mesh
  (default `off`).

Coordinates follow glTF: right-handed, +Y up, meters.

### Models of primitives

```meshbox
palette house
  w #c8b090
  r #8a3324
  s #707070

model wall palette=house unit=0.0625
  box      size=12x8x10 key=w top=r
  wedge    size=14x10x5 at=-1,10,-1 key=r
  cylinder radius=1.5 height=6 segments=8 at=9,10,3 key=s
```

`model NAME palette=P` is made of primitives, one per line, in units of `unit=`
meters (default `1/16`). Sizes and radii are decimals from 1/64 to 65536 units;
`WxDxH` is the width (along +X), depth (along +Z) and height (along +Y), as for
voxels.

| Primitive | Options | Placed by `at=x,y,z` (default `0,0,0`) | Face groups |
| --- | --- | --- | --- |
| `box` | `size=WxDxH` | its minimum corner | `top`, `bottom`, `front`, `back`, `left`, `right` |
| `wedge` (a ramp) | `size=WxDxH` | its minimum corner; full height at the back (-Z), none at the front | `top` (the slope), `bottom`, `back`, `left`, `right` |
| `prism` (a gable roof) | `size=WxDxH` | its minimum corner; the ridge runs along Z at the middle of X | `top` (both slopes), `bottom`, `front`, `back` |
| `cylinder` | `radius=`, `height=`, `segments=` (3 to 64, default 8) | the center of its base | `top`, `bottom`, `sides` |
| `cone` | `radius=`, `height=`, `segments=` | the center of its base | `bottom`, `sides` |
| `sphere` | `radius=`, `segments=`, `rings=` (2 to 64, default half the segments, at least 2) | its center | `top` and `bottom` (the caps), `sides` |
| `plane` | `size=WxD` | its minimum corner; one-sided, facing +Y | none |
| `rock` | `size=WxDxH`, `seed=`, `roughness=` (0 to 60, default 40), `facets=low` or `medium`, `keys=` | the middle of its base | `top`, `bottom`, `sides` |

- `key=` colors the whole shape. A group's option overrides it for those faces;
  `sides=` sets every group between the top and the bottom, and a named side (such
  as `front=` on a box) wins over it. A group a primitive does not have is an error.
- Normals are flat unless `normals=smooth` is given, on the model (for every
  primitive) or on a primitive's line. Smooth normals average, at each corner, the
  normals of the shape's faces of the same key that meet there at less than
  `crease=` degrees (0 to 180, default 45, on the model or the line): a sphere is
  round, a cylinder's sides are round and its caps stay sharp. `crease=` without
  smooth normals is an error. The preview shades faces flat either way.
- Faces come in a fixed order. Every shape but the plane is closed, unless a group
  is keyed with a fully transparent color: its faces are left out. A face that a
  scale or a turn collapses to no area is left out too. Angles come from a series
  computed in the crate, not from the platform's `sin` and `cos`, so a model gives
  the same bytes on every platform.
- `wind=W` on a primitive's line gives it a [wind weight](#ambient-occlusion-and-wind):
  0 at its lowest corner, `W` at its highest.
- `origin=x,y,z` is the pivot in units (default: the middle of the base of the box
  around the shapes' corners, so that a cylinder of three segments is as wide as its
  corners). Voxel models and models of primitives share one space of
  names.

### Composed models

```meshbox
palette house
  w #c8b090
  r #8a3324
  d #5a3a20
  y #f0d060

voxels door 2x1x3 palette=house
  level 0
    dd
  level 1
    dd
  level 2
    dd

model lamp palette=house unit=0.0625
  cylinder radius=0.25 height=2 segments=6 key=d
  sphere radius=0.5 at=0,2.5,0 key=y

model cottage palette=house unit=0.0625
  part walls   box size=12x10x8 key=w
  part roof    prism size=14x12x5 at=-1,8,-1 key=r
  part door    use=door at=6,0,10.5
  part lamp    use=lamp at=2,4,10 rotate=30,0,0
  mirror x part=lamp as=lamp_right
```

A model's lines are its parts: a primitive, or another model with `use=NAME`, of
voxels or of primitives. `part NAME` names a part; unnamed parts are fine.

- `at=x,y,z` places the used model's origin, in this model's units; the used model
  keeps its own `unit=`, so a prop is the same size wherever it is used. A
  primitive's `at=` keeps its meaning from the table above.
- `rotate=x,y,z` turns a part by whole degrees (-360 to 360) about X, then Y, then Z,
  each counter-clockwise seen from that axis's positive end, around its `at=`.
  Quarter turns are exact; other angles come from the crate's own series, the same
  bits everywhere.
- `scale=s` or `scale=x,y,z` scales a part (1/1024 to 1024) before it is
  turned. A negative scale is an error; `mirror x|y|z part=A as=B` adds a copy of the
  part `A`, written before it, reflected across the plane through the model's origin,
  with its faces still facing out.
- The default origin is the middle of the base of the box around the parts, mirrored
  copies aside. A used model counts as the box around its own box, turned and
  scaled: exact for quarter turns, and larger than the geometry for other angles.
- Parts keep the order of their lines, mirrored copies included: a model's own
  primitives in their order, then the models it uses in theirs. Translucent
  triangles blend in that order, so a translucent primitive written after a
  translucent used model is still drawn before it.
- A model's mesh (`Document::mesh`, `Export::meshes`) merges the meshes of the
  models it uses where its parts put them, its own shapes' opaque triangles first. In
  a glb, each part that uses a model is instead a child node with its own `matrix`
  that refers to that model's mesh, written once however many parts use it.
  `Document::glb` holds the limits to the meshes it writes, so a glb may fit where
  the merged mesh does not. A merged mesh whose nested scales leave `f32` is
  `LimitExceeded`.
- A model that uses itself, directly or not, is a `Cycle` error; nesting is bounded
  by `max_nesting`, and one glb has at most 65536 nodes.

#### Pivots and node names

```meshbox
palette wood
  w #94643a
  k #3b2417

model chest_lid palette=wood unit=0.0625 origin=0,0,0
  box size=10x10x2 at=-5,0,-5 key=w

model chest palette=wood unit=0.0625 origin=0,0,0
  part base  box size=10x10x6 at=-5,0,-5 key=k
  part lid   use=chest_lid at=0,6,0 pivot=0,0,-5   ; the hinge at the lid's back edge
  part latch box size=2x1x2 at=-1,4,5 key=w pivot=1,2,0
```

`pivot=x,y,z` on a named part is the point it turns and scales about when animated,
as an offset from the part's place (a primitive's `at=`, or a used model's), in the
model's units. A part with a pivot keeps its own node in the glb even when it uses no
model: a primitive is then written as a mesh of its own around the pivot, and its node
is a `translation` to the pivot alone, so that a glTF animation can turn it there. A
pivoted part that uses a model has two nodes: `MODEL/PART` at the pivot, without a
mesh, and under it `MODEL/PART:rest`, which places the used model as the part says.
A mirrored copy pivots about the mirrored point. Pivots change no merged mesh.

Nodes are named by path, stable for a game to find a part by: the model's name for
the root, then `MODEL/PART/SUBPART`, each part's name (or the used model's, for an
unnamed part) under its parent part's path. Name the parts a game looks up: two
unnamed parts that use one model share a path. `Export::nodes` and `meshbox.json` list
each node with its parent, local matrix and pivot, in the glb's order; the pivoted
shape parts of a model come before its parts that use models. `meshbox render
--pivots` (or `PreviewOptions::pivots`) marks every pivot with a small cross in the
preview.

#### Clips

```meshbox
palette wood
  w #94643a
  k #3b2417

model chest_lid palette=wood unit=0.0625 origin=0,0,0
  box size=10x10x2 at=-5,0,-5 key=w

model chest palette=wood unit=0.0625 origin=0,0,0
  part base  box size=10x10x6 at=-5,0,-5 key=k
  part lid   use=chest_lid at=0,6,0 pivot=0,0,-5
  part latch box size=2x1x2 at=-1,4,5 key=w pivot=1,2,0

clip chest_open model=chest once tick_rate=60
  lid rotate_x 0:0 12:-100 16:-95 ease=linear
  latch move 0:0,0,0 6:0,0,1 ease=linear

clip latch_spin model=chest loop
  latch rotate_z 0:0 120:360 ease=linear
```

`clip NAME model=MODEL [once|loop] [tick_rate=60]` animates a model's pivoted parts,
counted in ticks as spritebox counts frames and Diamon its fixed tick. Each line under
it is a track: a part's path under the model (`lid`, or `lid/knob` for a part of the
model it uses), what it animates, then `TICK:VALUE` keys in order of their ticks, then
`ease=step` (the default: each key holds until the next) or `ease=linear`.
`rotate_x`, `rotate_y` and `rotate_z` take degrees, about the part's pivot; a part
turns about X, then Y, then Z. `move` takes an offset `x,y,z` from the pivot in the
model's units, and `scale` a number or `x,y,z`. Before its first key a track holds
that key's value, and after its last the last's. A clip's length is its last key's
tick: a `once` clip (the default) then stays there; a `loop` clip starts again, so its
length shows tick 0. Only parts with `pivot=` animate (a part without one keeps a
matrix, which glTF does not animate); an unknown part, or keys out of order, is an
error at its place.

`Document::sample(clip, tick)` gives each animated node's local transform at a tick,
`translation` in meters, `rotation` a unit quaternion and `scale`, by the glb node's
name, for a game that animates the model itself. The glb of the model has an
animation per clip, keyed in seconds (`tick / tick_rate`) with `STEP` or `LINEAR`
samplers, its `loop` and `tick_rate` in `extras`. Its quaternions are `sample`'s at
each key, from the crate's own trigonometry at a thousandth of a degree, so they are
the same on every platform. A linear turn is keyed at least every 90 degrees, so that
glTF's spherical interpolation follows the clip, and every tick when a node turns
about more than one axis at once or mixes stepped and linear turns. A turn faster than
90 degrees a tick is an error, and a document's clips make at most 1,048,576 keys
together.

The preview ends with a strip for each clip: its name, model, length and `loop` or
`once` above the model's 3/4 view at up to 8 ticks spread over the clip, side by side in
one box, each under its tick (`Document::preview_clip` draws one alone).
`PreviewOptions::frame_step` (`meshbox render --frame-step N`) draws every `N` ticks
instead, at most 32 frames. A `loop` clip's strip stops before its length, which
shows tick 0 again. A sheet's strips pose at most `max_triangles` triangles together;
a strip past that is drawn as its label alone, which says so.

### Derived models

```meshbox
palette house
  w #c8b090
  d #5a3a20
  k #202020
palette night from=house
  w #303848

voxels door 2x1x3 palette=house
  level 0
    dd
  level 1
    dd
  level 2
    dd

model hut palette=house unit=0.0625
  box size=8x8x6 key=w
  use=door at=4,0,8

model hut_night  = hut:recolor(night)
model hut_big    = hut:rotate_y(90):scale(2)
voxels door_trim = door:outline(k)
```

`model NAME = SOURCE:modifier:modifier` makes a model from another, with the
modifiers applied from left to right; the new model is of the source's kind.
`voxels NAME = ...` says that the source must be a voxel model. A derivation is one
word, without spaces around its `:`, and has at most 16 modifiers.

For every model:

- `flip_x`, `flip_y`, `flip_z` mirror it across the plane through its origin; faces
  keep facing out.
- `rotate_x(D)`, `rotate_y(D)`, `rotate_z(D)` turn it about its origin by 90, 180 or
  270 degrees, counter-clockwise seen from the axis's positive end, as `rotate=` does.
- `scale(n)` multiplies its unit by `n` (1/1024 to 1024), so the models it
  uses grow with it; the unit stays within 1/65536 to 1024 meters.
- `offset(x,y,z)` moves it by that many units from its origin.
- `recolor(PALETTE)` gives it another palette, which must have every key it uses.
- `swap(a,b)` exchanges two keys of its palette.

A voxel model's flips and turns move its voxels and its origin together; voxels of
a fully transparent key are empty. For a model of primitives, `recolor` and `swap`
change its own shapes, not the models it uses. For voxel models only:

- `hollow` empties the voxels whose six neighbors are all opaque.
- `pad(n)` adds `n` empty voxels on every side.
- `crop` shrinks the box to its solid voxels; an empty model is an error.
- `outline(KEY)` adds a one-voxel shell of `KEY` around the model: every empty voxel
  next to a solid one, by a face, in a box one voxel larger on every side.

`pad`, `crop` and `outline` keep the voxels where they are: the origin moves with
the box. A derivation that reaches back to itself, through other derivations or
`use=`, is a `Cycle` error; chains are bounded by `max_nesting`, and derived voxels
count toward `max_voxels`. A voxel source is read, not copied, until a modifier
changes it in place; every model made on the way, that copy included, must fit in
what is left of `max_voxels`, with the model it is made from when that one was made
on the way too; a model refused takes nothing from it. Every
modifier keeps the origin within 65536 units.

### Grids: extrude and lathe

```meshbox
palette wood
  .  transparent
  k  #3b2417
  w  #6b4423
  m  #8f97a3

grid fence_panel 8x6 palette=wood
  k......k
  kkkkkkkk
  k......k
  kkkkkkkk
  k......k
  k......k

grid barrel_profile 4x5 palette=wood
  www.
  wwwm
  wwww
  wwwm
  www.

model fence  = grid:fence_panel:extrude(2)
model barrel = grid:barrel_profile:lathe(12)
```

`grid NAME WxH [palette=P]` is a 2D grid of keys, written as a one-layer spritebox
sprite: `H` rows of `W` keys, `.` for empty, so a sprite copied from a `.spritebox`
file needs only its directive renamed. `palette=` may be left out when the document
has exactly one palette. A grid is not a model; a derivation makes one from it,
as its source `grid:NAME:STEP`, and may go on with modifiers:

- `extrude(D)` stands the grid up as a voxel model `D` voxels deep (1 to the side
  limit): its rows run down from the top level, its columns along X, and it faces
  +Z. Voxel modifiers apply to it; its origin is the middle of its base and its unit
  1/16.
- `lathe(N)` takes the grid as a profile, its left column the axis: each row
  becomes a ring of `N` sides (3 to 64), one unit high, whose radius reaches the
  outer edge of the row's outermost cell, in that cell's key. Rings of the same
  radius and key in a row make one cylinder. The result is a model of primitives,
  closed but where rings of two radii meet (below): where two rings touch, a cap the other ring covers is left out, so rings
  of one radius join without a seam and translucent rings show no inner disk; rings
  of two radii meet on the wider one's whole cap, so a translucent wider ring shows
  the disk under the narrower one, whose wall ends on that cap. A recolor that makes
  a ring's key fully transparent leaves the ring it touched open there. Its origin is the
  foot of the axis, whatever the segments, and its unit 1/16.

Fully transparent keys are empty. Grids have names of their own, apart from
models.

### Terrain

```meshbox
palette field
  g #6aa84f
  s #c9b27c

terrain meadow 8x6 cell=1 step=0.25 palette=field style=smooth skirt=0.5
  heights
    000011110
    001122210
    012244210
    012344210
    001222100
    000111000
    000000000
  paint
    gggggggg
    ggggsssg
    ggggsggg
    ggssgggg
    gsgggggg
    sggggggg
```

`terrain NAME WxD palette=P` is ground of `W` by `D` square cells, along X and Z,
each `cell=` meters wide (default 1).

- `heights` is a grid of one character per corner of a cell, so `W + 1` by `D + 1`:
  `0` to `9`, then `a` to `z` for 10 to 35, each times `step=` meters (default
  0.25). Its rows run from the back (-Z) to the front (+Z), as a voxel model's levels
  do. Without `heights` or the edits below, the ground is flat at 0.
- `paint` is a grid of `W` by `D` palette keys, one per cell. Without it, `key=K`
  paints every cell; a terrain needs one or the other. A
  cell's key is visible: `.` and fully transparent keys are errors. Translucent keys
  are drawn after the opaque ones, as in models.
- `style=smooth` (the default) makes two triangles a cell with smooth normals, each
  corner's from the slopes to its neighbors; `style=flat` gives each triangle its own
  normal, for a low-poly look; `style=terraced` makes each cell a flat top at the
  height of its highest corner, with vertical sides where neighbors differ, in the
  higher cell's key. A smooth or flat cell is split along its shorter diagonal, from
  its back left corner to its front right one on a tie, so the result is the same
  everywhere.
- `skirt=DEPTH` closes the four sides with walls down to `DEPTH` meters below the
  lowest ground, for terrain seen at an edge.
- `chunk=N` splits the terrain's glb into chunks of `N` by `N` cells, the last ones
  smaller, each a child node `NAME_cX_cZ` with a mesh of its own, so a renderer can
  cull them; the terrain's own node has no mesh. Each triangle of the whole mesh goes
  to the chunk of its centroid, unchanged, so chunks share their edges' positions
  and normals exactly: no cracks, no lighting seams. `Export::chunks` lists them.

```meshbox
palette field
  g #6aa84f

terrain hills 64x64 cell=1 palette=field key=g
  noise   cell=16 octaves=3 roughness=50 seed=7 range=0..4
  raise   at=20,30 radius=6 by=2
  flatten at=40,10 radius=5 to=1
  set     at=0,0 to=-1
```

Heights can also be made, or changed, by lines applied in the order written, each
from where the previous left them (all 0 at the start); the `heights` grid is one of
them, and adds its heights where it is written.

- `noise cell=N range=LOW..HIGH [octaves=1] [roughness=50] [seed=0]` adds seeded value
  noise, mapped to `LOW..HIGH` meters, with the parameter names of spritebox's
  `texture`: lattice points `cell` corners apart (1 to 65536), each further octave
  (up to 8) at half the spacing and `roughness` percent (0 to 100) of the previous
  one's weight, and a `seed` from 0 to 2^64 - 1. Its random stream is SplitMix64 and
  its blend a smoothstep, both computed in the crate: the same seed gives the same
  heights on every platform, and a change to them is a breaking change noted in the
  CHANGELOG.
- `raise at=X,Z radius=R by=H` adds a smooth bump of `H` meters at the corner `X,Z`
  (decimals allowed), falling to nothing at `R` cells along a smoothstep; `lower` digs
  one.
- `flatten at=X,Z radius=R to=H` sets every corner within `R` cells to `H` meters,
  for building plots and paths.
- `set at=X,Z to=H` sets one corner, given in whole numbers.

Edits walk every corner of their terrain, each octave of noise once: in a document,
at most 16 times `max_terrain_vertices` corners in all.

```meshbox
palette field
  g #6aa84f
  G #93c47d
  d #8b5a2b
  s #d9c48f
  w #3d85c6b0

terrain meadow 32x32 palette=field key=g
  noise   cell=8 octaves=3 seed=7 range=0..3
  lower   at=22,22 radius=6 by=2.5
  rule    key=G height>2
  rule    key=d slope>35
  path    key=s width=2 points=2,30 10,20 16,16 26,6
  water   level=0.6 key=w
  borders dither=bayer4
```

Cells are painted in order: the `paint` grid or `key=`, then each `rule` in the order
written, then each `path`, on the heights the edits made.

- `rule key=K [slope>D|slope<D] [height>H|height<H]` paints the cells that meet every
  condition given: a cell's slope, in whole degrees from 0 to 89, is that of the mean
  of its edges' rises along X and Z, and its height the mean of its corners, in
  meters. Comparisons are strict, but a slope within rounding of `D` degrees, such
  as a ramp of exactly 45, may fall on either side.
- `path key=K [width=W] points=X,Z X,Z ...` paints the cells whose centers lie within
  `W / 2` cells (default width 1) of the line through the centers of the cells named,
  up to 4096 points.
- `water level=H key=K` adds a flat square at `H` meters over each cell whose lowest
  corner is below it, so its shore follows the cells' edges. Its triangles come last
  in the mesh (`Mesh::water_indices`), and a glb draws them with a material of their
  own, `water`, blended.
- `borders dither=bayer2|bayer4` splits each cell that meets a cell of another key,
  looking back, left, right then front, into 2 × 2 or 4 × 4 squares on its surface,
  colored by an ordered (Bayer) dither between the two keys: in the `k`-th row of
  squares from the border, counting from 0, the `(n - k) / 2` (rounded down) of
  lowest Bayer threshold take the neighbor's key, so half the first row and fewer
  further in, as pixel art dithers its transitions. The squares lie on the cell's own
  two triangles, so the ground keeps its shape. Off by default.

Rules and paths walk every cell, a path once a segment, and count with the edits
toward the bound on their work.

A terrain is a model: it shares their names, and it exports, previews and appears in
`meshbox.json` as they do, its origin the middle of the grid at height 0. No model can
use or derive from it. Its corners count toward `max_terrain_vertices`, and its sides
are bounded by `max_terrain_side`.

`Document::terrain_heights(name)` returns its corner heights as a `HeightGrid`:
`rows` along Z and `columns` along X, row-major from the back left corner, with the
field's size in meters as `scale`. Its rows and columns are those of Rapier's
`HeightField`, centered where the mesh is. Rapier's matrix stores them column-major,
so build it from rows, as `HeightGrid`'s example shows. Its collider splits every
cell along one diagonal and the mesh along the shorter one, so the two agree at the
corners but may differ between them. `meshbox render` writes the heights as
`terrain-NAME.heights`, little-endian `f32`, described in `meshbox.json`.

### Seeds and stability

Everything random in meshbox, terrain noise, trees, rocks, bushes and scatters,
comes from SplitMix64 of the crate's own (a stream, or its finalizer as a hash of a
lattice point), seeded from the `seed=` you write, with the floating-point steps
written out in the crate rather than left to a platform's math library (no `sin`,
`cos` or `powf`: turns come from the crate's own series). So a seed is a name for a
result:

- The same text and seed give the same voxels, meshes and instances on every
  platform, WebAssembly included, and in every later 0.x version until one whose
  CHANGELOG notes a change.
- Each algorithm is pinned and documented where it lives (`src/noise.rs`,
  `src/generate/`, `src/scatter.rs`), and tests hold its output to a committed hash,
  run on Linux and on `wasm32-wasip1` in CI.
- A change to any of them is a breaking change, made only in a new 0.x version and
  noted in its CHANGELOG.
- Seeds after a generator's own are its variants (`NAME_sSEED`), so a family of trees
  is one model and a count.

### Trees

```meshbox
palette forest
  t #5a3a22
  T #7a5232
  g #2f5e2a
  G #4f8a3a
  h #7fb24e

tree oak palette=forest seed=12 unit=0.0625
  trunk   height=24 radius=3 taper=0.6 key=t segments=6
  branch  levels=2 count=3 angle=35 length=0.6 jitter=20 key=T
  leaves  style=blob size=10 keys=g,G,h dither=bayer4
```

`tree NAME palette=P [seed=0] [unit=1/16]` grows a voxel model from a few
parameters and a seed: the same seed gives the same tree on every platform and in
every later 0.x version (a change is a breaking change noted in the CHANGELOG), and
other seeds give a family of variants. The model is a voxel model like any other,
named `NAME`, its origin at the trunk's foot: it exports, previews, derives and is
used as voxel models are. Sizes are in voxels.

- `trunk height=H [radius=2] [taper=0.7] [segments=8] key=K` stands up from the
  origin, a prism of `segments` sides narrowing from `radius` to `radius * taper`.
  Wood is never thinner than 0.9 voxels in radius, so that every part is joined to
  the next face to face.
- `branch [levels=2] [count=3] [angle=35] [length=0.6] [jitter=0] [key=K]` grows
  `count` branches from the tip of every branch of the level before (the trunk's for
  the first), `levels` times: each leans `angle` degrees from its parent, turned about
  it by evenly spaced angles plus a seeded jitter of up to `jitter` degrees either
  way, `length` times as long, narrowing by `taper`. There are `count^levels` tips,
  at most 4096. Its key is the trunk's unless given.
- `leaves [style=blob] [size=8] keys=K,K,... [dither=none]` puts leaves at every
  tip (the trunk's top without branches): `style=blob` a ball `size` across, give or
  take a seeded 15%, the blocky foliage of pixelated 3D; `style=cards` two crossed
  slabs a voxel thick and `size` wide. Leaf voxels are shaded across `keys` by height,
  from the lowest to the highest, with `dither=bayer2` or `bayer4` an ordered dither
  between them. Leaves fill only the voxels the wood leaves empty. `wind=W` gives
  the leaves a [wind weight](#ambient-occlusion-and-wind) of `W` at their top.

`ao=on` on the `tree` line bakes ambient occlusion into it, as on a voxel model.

`Document::generator(name)` gives its seed and the tips of its branches;
`Document::variants(name, n)` grows it from the `n` seeds `seed..seed + n` into a
document of models named `NAME_sSEED`, and `Document::preview_grid_with` draws them
in a grid, as `meshbox render --model NAME --variants N` does. A tree counts toward
`max_voxels` as a voxel model does, and its sides toward `max_voxel_side`; a tree
whose parts together test more than 2^26 voxels is refused before it is drawn.

### Rocks and bushes

```meshbox
palette stone
  s #5c6370
  S #8f97a3
  m #3e4450

palette forest
  g #2f5e2a
  G #4f8a3a
  h #7fb24e
  r #c8463c
  y #e8c23a

rock boulder palette=stone seed=3 size=12x8x10 roughness=40 facets=low keys=m,s,S
bush shrub palette=forest seed=5 size=10x7x10 keys=g,G,h flowers=r,y density=10 dither=bayer2
```

`rock NAME palette=P [unit=1/16] [origin=] size=WxDxH [seed=0] [roughness=40]
[facets=low] keys=K[,K[,K]]` is a model of one `rock` primitive, which models of
primitives may also use (with `at=`, `rotate=` and the other placing options): an
icosahedron whose 12 corners are pushed out or in by up to `roughness / 2` percent,
then split `facets` times (`low` once, 80 triangles; `medium` twice, 320), each new
corner moved by a seeded amount that halves with every split, and last stretched to
fill `size` exactly, its pivot under its middle on the ground. Its faces are flat,
in three groups by how much they look up: `top`, `sides` and `bottom`. `keys=` shades
them from the bottom up: one key for all, two for the rest and the top, three for
the bottom, the sides and the top; `key=` and the group options work as on any
primitive. With opaque keys a rock is closed: every edge is shared by two of its
triangles (unless the rock is much smaller than its distance from the origin, where
`f32` rounding may merge corners).

`bush NAME palette=P size=WxDxH keys=K,K,... [seed=0] [roughness=35] [dither=none]
[flowers=K,K,...] [density=10] [unit=1/16]` grows a voxel model: an ellipsoid of
`size` voxels with its center low, so that the ground cuts a flat base, its surface
made lumpy by seeded noise in blocks of two voxels (`roughness` from 0 to 100
percent). Only what is joined to its middle stays, and the column under its middle
is always solid, so it is never empty, nothing floats and it stands on the ground. Its voxels
are shaded by height across `keys`, dithered as a tree's leaves are, and about
`density` in 100 of its surface voxels become one of the `flowers` keys. Its origin
is under its middle, on the ground. `ao=on` bakes ambient occlusion into it and
`wind=W` makes all of it sway, `W` at its top.

Rocks and bushes are pinned as trees are: the same seed gives the same model on
every platform and in every later 0.x version. `Document::generator(name)` gives a
tree's, a bush's or a rock's seed and kind, and `Document::variants` and
`meshbox render --model NAME --variants N` make them from the seeds that follow. Only
a `rock` model is a generator: a model of primitives with rocks among them is not.
A bush counts toward `max_voxels` and `max_voxel_side` as a voxel model does.

### Ambient occlusion and wind

```meshbox
palette camp
  w #8a6a48
  s #707070
  g #3f7a3a
  G #5e9a48

voxels crate 3x3x2 palette=camp ao=on
  level 0
    www
    www
    www
  level 1
    ww.
    w..
    ...

model grass palette=camp unit=0.0625
  box   size=4x4x1 key=s
  plane size=1x6 at=1.5,7,2 rotate=90,0,0 key=g wind=0.4
```

`ao=on` on a voxel model, a tree or a bush bakes the classic voxel **ambient
occlusion** into its mesh: each corner of a face looks at the three voxels outside the
face that touch it, the two at its sides and the one on the diagonal, and is darker
for each that is opaque, from 3 (open) to 0 (both sides, the corner of a crease).
The mesh's `ao` holds it per vertex, 0 to 1, in the glb as the custom attribute
`_AO` (a `FLOAT` `SCALAR`): a shader multiplies the light by it. Faces merge
only where their corners agree, and only along a direction in which the occlusion
does not change, so the rectangles stay exact; each is split along its darker
diagonal so that a dark corner stays round instead of streaked. A face on the
model's outer bound sees nothing past it: it is open. Translucent voxels do not
occlude. The preview shades by it too.

`wind=W` (0 to 100) gives a **wind weight** per vertex for a shader to sway the
mesh by: the leaves of a tree (`leaves ... wind=`), the whole of a bush, or a
primitive. It grows linearly from 0 at the bottom of the swaying voxels, or of the
shape, to `W` at their top, so that a tree's crown sways and its trunk stays; other
vertices weigh 0. It is in the mesh's `wind` and in the glb as `_WIND` (a
`FLOAT` `SCALAR`). A voxel model sways by its keys: every voxel of a swaying key
does, so give the leaves keys of their own (a trunk keyed like the leaves sways too,
and a derived model that swaps keys moves the sway with them). The weight is measured
where the shape or the model puts it: a part keeps its own when used elsewhere, while
a derived model that turns a voxel model measures it again in its own frame. A flat
shape (no height) weighs 0.

A model without either has no such attribute and the same bytes as before. In a
composed model, parts without them get open corners (1) and no wind (0).

### Scattering

```meshbox
palette field
  g #4f8a3a
  G #2f5e2a
  p #b89a6a
  w #3a6ea5
  s #8f97a3

terrain meadow 32x32 step=0.25 palette=field key=g
  noise cell=8 range=0..12 seed=3
  path key=p width=2 points=0,16 31,16
  water level=0.5 key=w

bush shrub palette=field seed=5 size=10x7x10 keys=G,g
rock boulder palette=field seed=3 size=12x8x10 keys=s

scatter garden on=meadow seed=4
  place shrub variants=3 spacing=1.5 density=0.4 slope<25 height=0.5..3 avoid=p,w
  place boulder spacing=5 density=0.05 near=shrub:4 rotate=random scale=0.8..1.2
```

`scatter NAME on=TERRAIN [seed=0] [instancing=gpu]` places models over a terrain as
instances, not merged geometry: `Document::scatter` gives each model's list of
transforms, `Document::scatter_glb` a glb that draws each mesh once, and
`meshbox render` writes it as `scatter-NAME.glb` and lists the instances in
`meshbox.json`. The terrain is not in it: both stand on the terrain's origin.
`Document::preview_scatter` draws the scene, the terrain with every instance on it,
and the preview sheet ends with it.

Each `place MODEL spacing=S density=D` line, in order, throws `D` darts a square
meter over the terrain, seeded, and keeps those that pass its filters and are at
least `S` meters from every instance placed so far (dart throwing, which samples a
Poisson disk). Its options:

- `slope<DEG`: no steeper cell (a slope of `DEG` itself passes), by its mean slope as
  a painting rule measures it; `DEG` is whole degrees, 0 to 90.
- `height=LOW..HIGH`: the surface's height under the instance, in meters.
- `avoid=K,K,...`: no cell painted with these keys; a water key avoids the cells
  under water.
- `near=MODEL:DIST`: within `DIST` meters of an instance of `MODEL` that any earlier line
  placed.
- `variants=N`: for a tree, bush or rock, a seeded pick among its `N` variants
  (`NAME_sSEED`, as `Document::variants` makes them).
- `rotate=random`: a seeded turn about Y; `scale=LOW..HIGH`: a seeded uniform scale.
- A `mask` block under the line, a row of `#` (open) and `.` (closed) for each row
  of cells, limits it to the open cells.

Every instance sits on the terrain's ground (under water, on the bed): the plane of the cell's triangle under it,
or a terraced cell's top. The same seed gives the same instances on every platform
and in every later 0.x version; the algorithm is pinned in `src/scatter.rs`. With
`instancing=gpu`, the glb has a node per model drawn with `EXT_mesh_gpu_instancing`;
with `instancing=nodes`, a node per instance for viewers without it. The `place` lines throw
at most 2^24 darts, place at most 262144 instances and test at most 2^28 distances (a
dart against an instance near it), all of a document's scatters together.

### Imports

```text
import palettes.meshbox
import "art/props.meshbox"
```

`import NAME` brings in another file's definitions; the name may be quoted, and is one
token, as everywhere in the format (spaces split it outside parentheses). The
caller's loader reads it (see below), so nothing touches the file system unless the
loader does. Names resolve the same on every platform: against the
importing file's directory unless they start with `/`, a drive (`C:/`) or a network
share (`//server/share`); `\` is `/`; and `.` and `..` are resolved by name, never
above a root. A drive-relative name such as `C:part.meshbox` is refused. Imports in a
cycle are an error, and so is a file first reached through more than `max_nesting`
imports (or 256, whichever is less).

## Output

- **Meshes.** `Document::mesh` gives a `Mesh`: positions, normals and UVs as `f32`,
  `u32` indices, counter-clockwise front faces, opaque triangles first and
  translucent ones after them (`opaque_indices` and `translucent_indices`). Faces
  between two opaque voxels, or two voxels of one translucent key, are dropped; an opaque face against a translucent
  voxel is kept, and so are both faces between different translucent keys. Faces of
  one key and direction in a plane are merged into rectangles by greedy meshing, in a
  fixed order, so the same text gives the same bytes.
  Each rectangle has its own four vertices. In a model of primitives, vertices of
  equal position, normal and UV are welded, the first of each in the order they are
  made kept, so a vertex is shared wherever its faces agree; `max_vertices` counts
  them as they are made, before welding. A composed model's merged mesh joins its
  parts' meshes as they are.
- **The palette texture.** Every palette of a document in one RGBA8 image, one row
  per palette and one texel per key; each key's UV is its texel's center. Every model
  of a document samples this one texture, so a renderer can draw them all with one
  texture: one opaque material, and one blended material for the translucent
  triangles. A document whose palettes have no keys has no texture (`palette_texture`
  is `None`), and `render` writes a 1×1 transparent `palette.png`.
- **Binary glTF.** `Document::glb(name)`, or `Document::export()` and
  `Export::glb_files()` for a file per model. Each file has one scene with one node at
  the model's origin and, when the model has faces, the palette texture embedded as
  PNG with nearest filtering and clamped edges, an opaque material for opaque keys and
  a blended one for translucent keys (or one for each distinct
  [material](#materials) of their keys), the custom attributes `_AO` and `_WIND`
  when the model has them, and an animation for each clip of the model. The
  showcase's files pass
  the Khronos glTF Validator with no errors or warnings. Diamon's `gltf` feature
  imports those without `_AO` or `_WIND`; custom attributes, though valid glTF,
  need the Rust `gltf` crate's `extras` feature, which Diamon does not enable yet.
- **Preview sheets.** `Document::preview` draws each model from the front, the right,
  the top and a 3/4 view from the front right, with its name and size above, using a
  fixed-point software rasterizer: the same pixels on every platform. After the
  models, a row per scatter draws its scene: a 3/4 view of the terrain with every
  instance on it (`Document::preview_scatter` alone), `scale` pixels a terrain cell;
  a scene's triangles, every instance's counted, are within `max_triangles`, or the
  sheet draws its terrain alone and says so. Last, a row per clip draws its strip:
  the 3/4 view of its model at each of its frames, under its tick
  (`Document::preview_clip` alone).

## Writing models with an assistant

The loop is: write the text, run `meshbox render`, look at `preview.png`, correct the
text.

- **Read the four views** left to right: the front (looking toward -Z), the right
  side (looking toward -X), the top (looking down, the back at the top, exactly as
  each `level` block is written) and a 3/4 view from the front right. The top view's
  grid lines mark voxel boundaries, so a voxel's column and row can be counted.
- **Use `meshbox check <file> --json`** (`-` for standard input) for diagnostics:
  each has a stable `code`, and a `line` and `column` when it concerns a place in a
  file.
- **Keep to a scale.** At the default `unit=1/16`, sixteen voxels are a meter; a
  character is 24 to 32 voxels tall, a door about 32.
- **Put pivots at the feet.** The default origin is the center of the bottom face,
  which is where most engines place and rotate props.
- **Shade with keys.** Faces are flat colors; a lighter key on top layers and a darker
  one at the base read better than one color throughout.

## From memory, and in WebAssembly

```rust
use meshbox::{Document, Error, ErrorCode, Limits};

fn main() -> Result<(), Error> {
    let mut loader = |name: &str| match name {
        "palettes.meshbox" => Ok("palette p\n  a #ffffff\n".to_owned()),
        _ => Err(Error::new(ErrorCode::Io, format!("no file {name}"))),
    };
    let text = "import palettes.meshbox\nvoxels dot 1x1x1 palette=p\n  level 0\n    a\n";
    let document = Document::parse_with_loader(text, &Limits::default(), &mut loader)?;
    assert!(document.model("dot").is_some());
    Ok(())
}
```

Parsing and rendering never touch the file system: imports go through the loader,
and every output is returned in memory (only `png::write_file`, when called, writes a
file). [`examples/embedded.rs`](examples/embedded.rs) builds
glb files from text compiled into the program and builds for
`wasm32-unknown-unknown`.

## Command-line tool

```text
meshbox check <file> [--json]
meshbox render <file> --out <dir> [--scale <n>] [--model <name>] [--variants <n>] [--pivots] [--frame-step <n>] [--json]
```

- `check` prints each diagnostic as `file:line:column: error[code]: message` on
  standard error (`file: error[code]: message` when it has no place), or one JSON
  object on standard output with `--json`: `version`, `file` (absent when the
  arguments cannot be read), `ok`, `diagnostics` (each with `code`, `severity`, `message`, `line` and `column`
  when it has a place, and `file` for an imported file) and `written`.
- `render` writes `model-NAME.glb` for each model, `terrain-NAME.heights` for each
  terrain (its height grid), `palette.png` (the whole
  document's palette texture), `preview.png` and `meshbox.json`, which lists each
  model's file, size, origin, unit, bounds, triangle and vertex counts, glb
  materials and, for a composed model or a chunked terrain, its glb nodes and, for a
  terrain, its heights file, and `scatter-NAME.glb` for each scatter with its
  instances listed in the manifest, as
  [docs/meshbox-json.md](docs/meshbox-json.md) documents. `--model`
  limits the glb files, the heights, the preview and the manifest to one model, and
  writes no scatter; without it, the preview ends with each scatter's scene. Nothing is
  written when the file has errors or an output does not fit the limits; if a write
  fails, the files written before it stay and `written` lists them. `--scale` is the
  preview's pixels per voxel in the front, right and top views, 1 to 32 (default 8);
  the 3/4 view is drawn a quarter larger.
  `--variants N` (1 to 256, with `--model`) renders the generated model grown from
  `N` seeds instead: a glb for each, `NAME_sSEED`, and a preview of their 3/4 views
  in a grid as near square as `N` makes, three by three for 9. `--pivots` marks
  each part's pivot with a cross in the preview. The preview ends with a strip of
  frames for each clip of a model it draws, up to 8 spread over the clip, or every
  `--frame-step N` ticks (1 to 1048576), at most 32.
- `<file>` may be `-` for standard input, whose imports are read relative to the
  current directory; a file's imports are read relative to the file.
- Exit statuses: 0 success; 1 the file has errors, or what is asked of it cannot be
  done (an unknown `--model`, an output past the limits, two models whose names
  differ only in case, whose files would collide); 2 bad usage, or an output
  that is a symbolic link or would replace an input (a hard link is not detected); 3
  an I/O error.

## Errors

`Document::parse` returns the first error; `meshbox::check` returns the errors it
finds, up to 1000, ordered by position. It reports what it can rather than every
fault: a line may stop being read at its first fault, and an error that follows from
another may also be reported. A model built on a model that failed, through `use=` or a derivation, is
not checked further: its own errors show once the first model is fixed. A model left
unmade because the voxel budget ran out after an earlier error counts as failed. Each `Error` has a stable `code`, a `message`, a
1-based `position` when it concerns a place (line, and column counted in characters)
and, for an error in an imported file, that file's name. The codes and their JSON names:

| Code | JSON | Meaning |
| --- | --- | --- |
| `Syntax` | `syntax` | Malformed text: an unknown directive, a missing value, bad indentation |
| `InvalidArgument` | `invalid_argument` | A value that is not valid: out of range, or malformed such as the color `#ff00` |
| `UnknownName` | `unknown_name` | A palette, model or key that is not defined |
| `DuplicateName` | `duplicate_name` | A second definition of a name |
| `SizeMismatch` | `size_mismatch` | A grid whose rows or columns do not match the size |
| `Cycle` | `cycle` | Palettes or imports that refer to each other in a circle |
| `LimitExceeded` | `limit_exceeded` | Input or output beyond the `Limits` |
| `EncodeError` | `encode_error` | Output that cannot be encoded |
| `Io` | `io` | A file could not be read or written |

## Limits

`Limits` bounds the work any input can cause. The functions with `_with` in their
names take one, and the others (`Document::parse`, `check` and so on) use the
defaults, which suit hand-written files and untrusted input. Parsing takes memory in
proportion to the text, to the voxels models declare and to the corners terrains
declare, which `max_text_bytes`, `max_voxels` and `max_terrain_vertices` bound, and keeps the first 1000 errors by position.

| Limit | Default | Bounds |
| --- | --- | --- |
| `max_text_bytes` | 4194304 | Bytes of text, imported files included |
| `max_definitions` | 4096 | Top-level definitions, and top-level lines (imports included) of any one file |
| `max_palette_colors` | 256 | Keys in one palette |
| `max_voxel_side` | 256 | Width, depth or height of one voxel model |
| `max_terrain_side` | 1024 | Width or depth of one terrain in cells |
| `max_terrain_vertices` | 4194304 | Corners of all terrains together; edits and painting walk at most 16 times as many |
| `max_voxels` | 16777216 | Voxels of all models together |
| `max_triangles` | 1048576 | Triangles in one model's mesh; a preview counts a used model's triangles before they are moved, so those a part's scale would collapse count too |
| `max_vertices` | 4194304 | Vertices of all meshes together |
| `max_image_side` | 8192 | Side of any image created |
| `max_image_pixels` | 16777216 | Pixels of any image created |
| `max_nesting` | 32 | Depth of `from=` chains, of models used in models or derived from models, and of imports to reach a file the first time (at most 256 for imports) |

## Limitations

- Rotations are whole degrees.
- Faces are colors from the palette texture, one texel a key: a `cutout` key's face
  is drawn whole or not at all.
- Greedy meshing is fast, not minimal, and leaves T-junctions where large and small
  rectangles meet; every corner is exact, so there are no cracks.
- Previews are orthographic, with one fixed light.

## License

MIT
