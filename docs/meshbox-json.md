# meshbox.json

`meshbox render` writes `meshbox.json` next to the files it renders: one object that names them and describes each model. A test (`tests/cli.rs`) renders the showcase and checks that the file has exactly the fields below, at every level.

The file is UTF-8 JSON, written in a fixed order. `version` changes when a field changes meaning or goes away; new fields may be added within a version.

## The file

| Field | Type | Meaning |
| --- | --- | --- |
| `format` | string | Always `"meshbox"`. |
| `version` | integer | The layout's version: `2` since 0.5.0, whose node names are paths (`1` before). |
| `generator` | string | `meshbox` and the crate's version. |
| `palette` | string | The palette texture's file, `palette.png`. |
| `preview` | string | The preview sheet's file, `preview.png`. |
| `models` | array of models | Each model rendered, in the order rendered. |
| `scatters` | array of scatters | Each scatter, in definition order; empty with `--model`. |

## A model

| Field | Type | Meaning |
| --- | --- | --- |
| `name` | string | The model's name. |
| `file` | string | Its glb, `model-NAME.glb`. |
| `size` | array of 3 integers, or `null` | A voxel model's width, depth and height in voxels; `null` for a model of primitives or a terrain. |
| `origin` | array of 3 numbers | The pivot in the model's units, `[x, y, z]`; for a terrain, in cells, with `y` 0. |
| `unit` | number | The side of one unit, in meters: a terrain's cell. |
| `bounds` | object, or `null` | `min` and `max`, each `[x, y, z]` in meters from the origin, around every vertex of the model's mesh; `null` for an empty mesh. |
| `triangles` | integer | Triangles in the model's mesh, the models it uses included. |
| `vertices` | integer | Vertices in that mesh, after equal ones are welded; a chunked terrain's glb welds each chunk apart, so its chunks may hold a few more in all. |
| `materials` | array of strings | The glb's materials, in order: `"opaque"` when the mesh has opaque triangles, `"translucent"` when it has translucent ones, `"water"` when a terrain has water over at least one cell. |
| `nodes` | array of nodes | The glb's nodes for a model that uses others or has pivoted parts, its own first, and for a terrain split into chunks (`chunk=`), its own node without a mesh and a child `NAME_cX_cZ` for each chunk; empty for a model with one node. |
| `heights` | object, or `null` | A terrain's height grid, for a physics engine; `null` for any other model. |

## A node

| Field | Type | Meaning |
| --- | --- | --- |
| `name` | string | Its path, stable for a game to find a part by: the model's name for the first node, then `MODEL/PART/SUBPART`, each part's name (the used model's for an unnamed part, so two unnamed uses of one model share a path) under its parent part's path. A pivoted part that uses a model has a second node, `MODEL/PART:rest`, under its pivot node. A terrain's chunks are `NAME_cX_cZ`. |
| `model` | string | The model the node stands for. The node draws that model's own mesh, without the models it uses and its pivoted shape parts (they are its children); a model with no triangles of its own, as one made of uses only, gives a node without a mesh. A pivoted shape part's node draws that part alone and stands for the model whose part it is; a pivoted use's pivot node draws nothing and stands for the used model. A terrain's chunk nodes stand for the terrain and draw one chunk each. |
| `parent` | integer, or `null` | The index of its parent in `nodes`; `null` for the first node. |
| `matrix` | array of 16 numbers, or `null` | Where the node sits in its parent: a column-major 4×4 matrix in meters, as glTF writes it; `null` for the first node and for a terrain's chunks, which sit where the terrain does. A pivot node's is a translation to its pivot alone, which the glb writes as `translation` (with an identity `rotation` and `scale`) so that an animation can turn the node about its pivot. |
| `pivot` | array of 3 numbers, or `null` | For a part with `pivot=`, its pivot in the units of the model whose part it is: the part's place plus the offset written. `null` for every other node. |
| `children` | array of integers | The indices of its children in `nodes`. |

## Heights

A terrain's heights are a file of little-endian 32-bit floats, `rows × columns` of them, row-major: rows from the back (-Z) to the front (+Z), each from the left (-X) to the right (+X). The field is centered on the terrain's origin, as its mesh is: that is the order and orientation of Rapier's `HeightField` (see `meshbox::HeightGrid`).

| Field | Type | Meaning |
| --- | --- | --- |
| `file` | string | The heights' file, `terrain-NAME.heights`. |
| `rows` | integer | Rows along Z: the terrain's depth in cells plus one. |
| `columns` | integer | Columns along X: its width in cells plus one. |
| `scale` | array of 3 numbers | The field's size in meters: `[width, 1, depth]`; the heights are in meters. |

## A scatter

A scatter's instances stand on its terrain, in meters from the terrain's origin (the middle of its grid at height 0), as the terrain's glb places its mesh. Its glb holds the meshes of the models it draws, each once, but not the terrain.

| Field | Type | Meaning |
| --- | --- | --- |
| `name` | string | The scatter's name. |
| `file` | string | Its glb, `scatter-NAME.glb`. |
| `terrain` | string | The terrain it stands on. |
| `instancing` | string | `"gpu"`: the glb has a node per model with `EXT_mesh_gpu_instancing`; `"nodes"`: a node per instance, `MODEL_N`, under a node per model. |
| `groups` | array of groups | The instances by the model drawn, in the order each is first placed. |

## A group

| Field | Type | Meaning |
| --- | --- | --- |
| `model` | string | The model drawn: the model placed, or with `variants=` its variant `NAME_sSEED`, whose mesh is in the scatter's glb. |
| `source` | string | The model the `place` line names. |
| `seed` | integer, or `null` | The variant's seed; `null` without `variants=`. |
| `instances` | array of arrays of 8 numbers | Each instance as `[tx, ty, tz, qx, qy, qz, qw, scale]`: its translation in meters, its turn about Y as a unit quaternion and its uniform scale. |
