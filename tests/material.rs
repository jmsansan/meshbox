//! Material properties per palette key (#35): `material` blocks, the glb's
//! materials and the preview.

mod common;

use std::collections::BTreeSet;

use common::json::{self, Json};
use meshbox::{Color, Document, ErrorCode, PreviewOptions, check};

const HOUSE: &str = "\
palette house
  .  transparent
  w  #c8a070
  y  #ffd27a
  l  #3f7a3a80
  m  #9aa0a8

material house
  y  emissive=2.0     ; lit window
  l  cutout           ; leaf cards
  m  metallic=1 roughness=0.4

voxels cottage 4x1x2 palette=house
  level 0
    wylm
  level 1
    ww.w
";

fn at(text: &str) -> Vec<(usize, usize, ErrorCode)> {
    check(text)
        .iter()
        .map(|e| {
            let p = e.position.expect("position");
            (p.line, p.column, e.code)
        })
        .collect()
}

/// A glb's JSON chunk and its binary chunk.
fn read(glb: &[u8]) -> (Json, Vec<u8>) {
    let json_len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let text = std::str::from_utf8(&glb[20..20 + json_len]).unwrap();
    let doc = json::parse(text.trim_end_matches(' '));
    let rest = &glb[20 + json_len..];
    (doc, rest[8..].to_vec())
}

fn bytes<'a>(bin: &'a [u8], doc: &Json, accessor: usize) -> &'a [u8] {
    let a = doc.get("accessors").at(accessor);
    let view = doc.get("bufferViews").at(a.get("bufferView").usize());
    let offset = view.get("byteOffset").usize();
    &bin[offset..offset + view.get("byteLength").usize()]
}

fn words(bin: &[u8], doc: &Json, accessor: usize) -> Vec<u32> {
    bytes(bin, doc, accessor)
        .chunks(4)
        .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
        .collect()
}

fn floats(bin: &[u8], doc: &Json, accessor: usize) -> Vec<f32> {
    bytes(bin, doc, accessor)
        .chunks(4)
        .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
        .collect()
}

fn strings(list: &Json) -> Vec<String> {
    (0..list.len())
        .map(|i| list.at(i).str().to_owned())
        .collect()
}

#[test]
fn material_blocks_give_keys_properties() {
    let doc = Document::parse(HOUSE).unwrap();
    let house = doc.palette("house").unwrap();
    let y = house.material('y').unwrap();
    assert_eq!(y.emissive(), Some(2.0));
    assert!(!y.cutout() && !y.unlit() && !y.double_sided());
    assert!(house.material('l').unwrap().cutout());
    let m = house.material('m').unwrap();
    assert_eq!((m.metallic(), m.roughness()), (Some(1.0), Some(0.4)));
    assert_eq!(house.material('w'), None);
    let keys: Vec<char> = house.materials().iter().map(|&(k, _)| k).collect();
    assert_eq!(keys, ['y', 'l', 'm']);
    let flags =
        Document::parse("palette p\n  a #ffffff\nmaterial p\n  a unlit double_sided\n").unwrap();
    let a = flags.palette("p").unwrap().material('a').unwrap();
    assert!(a.unlit() && a.double_sided());
    assert_eq!(a.emissive(), None);
}

#[test]
fn a_palette_from_another_has_its_materials() {
    let doc = Document::parse(
        "palette a\n  l #00ff00\n  y #ffff00\nmaterial a\n  l cutout\n  y unlit\n\
         palette b from=a\n  l #ff8800\npalette c from=b\nmaterial c\n  y emissive=3\n",
    )
    .unwrap();
    let b = doc.palette("b").unwrap();
    assert!(
        b.material('l').unwrap().cutout(),
        "a replaced color keeps it"
    );
    assert!(b.material('y').unwrap().unlit());
    let c = doc.palette("c").unwrap();
    assert!(c.material('l').unwrap().cutout(), "through a chain");
    let y = c.material('y').unwrap();
    assert_eq!(
        (y.emissive(), y.unlit()),
        (Some(3.0), false),
        "its own block wins, whole"
    );
}

#[test]
fn material_errors_are_at_their_place() {
    let p = "palette p\n  a #ffffff\n";
    // A key not in the palette, and a palette that does not exist.
    assert_eq!(
        at(&format!("{p}material p\n  b cutout\n")),
        [(4, 3, ErrorCode::UnknownName)]
    );
    assert_eq!(
        at(&format!("{p}material q\n  a cutout\n")),
        [(3, 10, ErrorCode::UnknownName)]
    );
    // A key given twice, in one block or two.
    assert_eq!(
        at(&format!(
            "{p}material p\n  a cutout\nmaterial p\n  a unlit\n"
        )),
        [(6, 3, ErrorCode::DuplicateName)]
    );
    // Properties: unknown, repeated, out of range, missing or extra values.
    assert_eq!(
        at(&format!("{p}material p\n  a shiny\n")),
        [(4, 5, ErrorCode::Syntax)]
    );
    assert_eq!(
        at(&format!("{p}material p\n  a cutout cutout\n")),
        [(4, 12, ErrorCode::Syntax)]
    );
    assert_eq!(
        at(&format!("{p}material p\n  a metallic=2\n")),
        [(4, 14, ErrorCode::InvalidArgument)]
    );
    assert_eq!(
        at(&format!("{p}material p\n  a emissive=x\n")),
        [(4, 14, ErrorCode::Syntax)]
    );
    assert_eq!(
        at(&format!("{p}material p\n  a roughness\n")),
        [(4, 5, ErrorCode::Syntax)]
    );
    assert_eq!(
        at(&format!("{p}material p\n  a unlit=1\n")),
        [(4, 5, ErrorCode::Syntax)]
    );
    assert_eq!(
        at(&format!("{p}material p\n  a\n")),
        [(4, 4, ErrorCode::Syntax)]
    );
    // The block itself.
    assert_eq!(
        at(&format!("{p}material p\n")),
        [(3, 10, ErrorCode::Syntax)]
    );
    assert_eq!(at(&format!("{p}material\n")), [(3, 9, ErrorCode::Syntax)]);
    assert_eq!(
        at(&format!("{p}material p extra\n  a unlit\n")),
        [(3, 12, ErrorCode::Syntax)]
    );
    // Errors in one line leave the others checked.
    assert_eq!(
        at(&format!("{p}material p\n  a shiny\n  b unlit\n")),
        [(4, 5, ErrorCode::Syntax), (5, 3, ErrorCode::UnknownName)]
    );
}

#[test]
fn a_palette_with_errors_gives_no_second_error() {
    let errors = at("palette p\n  a #zzzzzz\nmaterial p\n  a cutout\n");
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].0, 2);
}

/// Each primitive of the glb uses the material of the keys its triangles show.
#[test]
fn the_glb_groups_faces_by_their_keys_material() {
    let doc = Document::parse(HOUSE).unwrap();
    let texture = doc.palette_texture().unwrap().unwrap();
    let key_of = |uv: [f32; 2]| {
        "wylm"
            .chars()
            .find(|&k| texture.uv("house", k) == Some(uv))
            .expect("a key's UV")
    };
    let (gltf, bin) = read(&doc.glb("cottage").unwrap());
    let materials = gltf.get("materials");
    let names: Vec<&str> = (0..materials.len())
        .map(|i| materials.at(i).get("name").str())
        .collect();
    assert_eq!(
        names.iter().copied().collect::<BTreeSet<_>>(),
        BTreeSet::from([
            "opaque",
            "opaque emissive=2",
            "opaque metallic=1 roughness=0.4",
            "translucent cutout",
        ]),
        "one material per distinct set of properties"
    );
    let expected = |name: &str| -> char {
        match name {
            "opaque" => 'w',
            "opaque emissive=2" => 'y',
            "opaque metallic=1 roughness=0.4" => 'm',
            "translucent cutout" => 'l',
            other => panic!("{other}"),
        }
    };
    let primitives = gltf.get("meshes").at(0).get("primitives");
    assert_eq!(primitives.len(), 4, "a primitive per material");
    let mut seen = BTreeSet::new();
    for i in 0..primitives.len() {
        let p = primitives.at(i);
        let material = p.get("material").usize();
        assert!(seen.insert(material), "one primitive per material");
        let uvs = floats(&bin, &gltf, p.get("attributes").get("TEXCOORD_0").usize());
        let keys: BTreeSet<char> = words(&bin, &gltf, p.get("indices").usize())
            .iter()
            .map(|&v| key_of([uvs[2 * v as usize], uvs[2 * v as usize + 1]]))
            .collect();
        assert_eq!(
            keys,
            BTreeSet::from([expected(names[material])]),
            "primitive {i}"
        );
    }

    // The properties, as glTF has them.
    let by_name = |name: &str| materials.at(names.iter().position(|n| *n == name).unwrap());
    let plain = by_name("opaque");
    assert!(plain.get("emissiveTexture").is_null());
    assert!(plain.get("alphaMode").is_null());
    assert!(plain.get("extensions").is_null());
    let glow = by_name("opaque emissive=2");
    assert_eq!(glow.get("emissiveTexture").get("index").usize(), 0);
    assert_eq!(
        (0..3)
            .map(|i| glow.get("emissiveFactor").at(i).num())
            .collect::<Vec<_>>(),
        [1.0; 3]
    );
    assert_eq!(
        glow.get("extensions")
            .get("KHR_materials_emissive_strength")
            .get("emissiveStrength")
            .num(),
        2.0
    );
    let leaf = by_name("translucent cutout");
    assert_eq!(leaf.get("alphaMode").str(), "MASK");
    assert_eq!(leaf.get("alphaCutoff").num(), 0.5);
    let metal = by_name("opaque metallic=1 roughness=0.4");
    let pbr = metal.get("pbrMetallicRoughness");
    assert_eq!(pbr.get("metallicFactor").num(), 1.0);
    assert!((pbr.get("roughnessFactor").num() - 0.4).abs() < 1e-6);
    assert_eq!(pbr.get("baseColorTexture").get("index").usize(), 0);
    assert_eq!(
        strings(gltf.get("extensionsUsed")),
        ["KHR_materials_emissive_strength"]
    );
    assert!(
        gltf.get("extensionsRequired").is_null(),
        "a viewer without them still draws the model"
    );
}

#[test]
fn weak_glow_unlit_and_double_sided_materials() {
    let doc = Document::parse(
        "palette p\n  a #ffffff\n  b #ff0000\n  c #00ff00\n\
         material p\n  a emissive=0.5\n  b unlit double_sided\n\
         voxels v 3x1x1 palette=p\n  level 0\n    abc\n",
    )
    .unwrap();
    let (gltf, _) = read(&doc.glb("v").unwrap());
    let materials = gltf.get("materials");
    let find = |name: &str| {
        (0..materials.len())
            .map(|i| materials.at(i))
            .find(|m| m.get("name").str() == name)
            .unwrap_or_else(|| panic!("{name}"))
    };
    let weak = find("opaque emissive=0.5");
    assert_eq!(weak.get("emissiveFactor").at(0).num(), 0.5);
    assert!(weak.get("extensions").is_null(), "no strength past 1");
    let flat = find("opaque unlit double_sided");
    assert!(!flat.get("extensions").get("KHR_materials_unlit").is_null());
    assert_eq!(flat.get("doubleSided"), &Json::Bool(true));
    find("opaque");
    assert_eq!(strings(gltf.get("extensionsUsed")), ["KHR_materials_unlit"]);
}

#[test]
fn materials_of_primitives_and_scatters_too() {
    let text = "\
palette p
  g #3a8a3a
  y #ffd27a
material p
  y unlit
model lamp palette=p
  box size=2x2x2 key=g
  box size=1x1x1 at=0,2,0 key=y
terrain field 4x4 palette=p key=g
scatter s on=field seed=1
  place lamp spacing=1 density=1
";
    let doc = Document::parse(text).unwrap();
    for glb in [doc.glb("lamp").unwrap(), doc.scatter_glb("s").unwrap()] {
        let (gltf, _) = read(&glb);
        let materials = gltf.get("materials");
        let names: BTreeSet<&str> = (0..materials.len())
            .map(|i| materials.at(i).get("name").str())
            .collect();
        assert_eq!(names, BTreeSet::from(["opaque", "opaque unlit"]));
    }
}

/// Every pixel of `image` of exactly `color`.
fn count(image: &meshbox::Image, color: Color) -> usize {
    image
        .pixels()
        .chunks(4)
        .filter(|p| *p == [color.r, color.g, color.b, color.a])
        .count()
}

#[test]
fn the_preview_draws_glowing_keys_unshaded() {
    let plain = "palette p\n  a #808080\nvoxels v 2x2x2 palette=p\n  level 0\n    aa\n    aa\n  level 1\n    aa\n    aa\n";
    let grey = Color::rgb(0x80, 0x80, 0x80);
    let options = PreviewOptions::default();
    let unlit = Document::parse(plain).unwrap().preview(&options).unwrap();
    assert_eq!(count(&unlit, grey), 0, "lit faces are shaded");
    for material in ["unlit", "emissive=1"] {
        let text = plain.replace("voxels", &format!("material p\n  a {material}\nvoxels"));
        let lit = Document::parse(&text).unwrap().preview(&options).unwrap();
        // Every face of every view, the top's grid lines aside, is the key's color.
        assert!(count(&lit, grey) > 4 * 4 * 4 * 3, "{material}");
    }
}

#[test]
fn the_preview_cuts_out_holes() {
    let options = PreviewOptions::default();
    let with = |l: &str, material: &str| {
        let text = format!(
            "palette p\n  a #c0392b\n  l {l}\n{material}voxels v 3x1x2 palette=p\n  level 0\n    ala\n  level 1\n    aaa\n"
        );
        Document::parse(&text).unwrap().preview(&options).unwrap()
    };
    let cutout = "material p\n  l cutout\n";
    let hole = Document::parse(
        "palette p\n  a #c0392b\n  l #3f7a3a\nvoxels v 3x1x2 palette=p\n  level 0\n    a.a\n  level 1\n    aaa\n",
    )
    .unwrap()
    .preview(&options)
    .unwrap();
    // Alpha under a half: not drawn at all, as if the voxel were empty.
    assert_eq!(with("#3f7a3a7f", cutout), hole);
    assert_ne!(with("#3f7a3a7f", ""), hole, "blended without cutout");
    // At least a half: drawn opaque, as an opaque key is.
    assert_eq!(with("#3f7a3a80", cutout), with("#3f7a3a", ""));
    assert_ne!(with("#3f7a3a80", ""), with("#3f7a3a", ""));
}

#[test]
fn a_palette_file_with_materials_apart_stays_a_palette_file() {
    // The palette block alone is what spritebox reads; the material block is
    // meshbox's, and a palette without one reads as before.
    let doc = Document::parse("palette p\n  a #ffffff\n").unwrap();
    assert!(doc.palette("p").unwrap().materials().is_empty());
}

#[test]
fn zero_glow_and_negative_zero_are_plain() {
    let doc = Document::parse(
        "palette p\n  a #ffffff\n  b #ffffff\nmaterial p\n  a emissive=0\n  b metallic=-0\n",
    )
    .unwrap();
    let p = doc.palette("p").unwrap();
    assert_eq!(p.material('a').unwrap().emissive(), None);
    let metallic = p.material('b').unwrap().metallic().unwrap();
    assert!(metallic == 0.0 && metallic.is_sign_positive());
}
