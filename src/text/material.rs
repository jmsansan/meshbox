//! `material PALETTE` (#35): properties of a palette's keys.

use std::collections::HashMap;

use super::lex::{Node, Token};
use super::{Parsed, Parser, check_name, decimal, no_children, palette_key};
use crate::material::Material;
use crate::palette::Palette;
use crate::{Error, ErrorCode};

/// The strongest glow, `emissive=`.
const MAX_EMISSIVE: f32 = 1000.0;

/// A `material` block as written, before its palette is looked up.
pub(super) struct MaterialDef<'a> {
    palette: Token<'a>,
    keys: Vec<(Token<'a>, char, Material)>,
}

/// A number from 0 to `max`.
fn amount(token: Token, max: f32, what: &str) -> Parsed<f32> {
    match decimal(token.text) {
        // `-0` is 0, so that it names and writes as 0.
        Some(v) if (0.0..=max).contains(&v) => Ok(v + 0.0),
        Some(_) => Err(token.error(
            ErrorCode::InvalidArgument,
            format!("{what} is 0 to {max}, not `{}`", token.text),
        )),
        None => Err(token.error(
            ErrorCode::Syntax,
            format!("Expected a number such as `0.5`, not `{}`", token.text),
        )),
    }
}

/// `KEY PROPERTY...`.
fn key_line<'a>(node: &Node<'a>) -> Parsed<(Token<'a>, char, Material)> {
    no_children(node, "a key's material")?;
    let tokens = &node.line.tokens;
    let key_token = tokens[0];
    let key = palette_key(key_token)?;
    if tokens.len() == 1 {
        return Err(key_token.end_error(
            "Expected the key's properties: `emissive=`, `cutout`, `unlit`, `metallic=`, `roughness=` or `double_sided`"
                .to_owned(),
        ));
    }
    let mut material = Material::default();
    let mut seen: Vec<&str> = Vec::new();
    for &t in &tokens[1..] {
        let (name, value) = match t.text.split_once('=') {
            Some((k, v)) => (
                k,
                Some(Token {
                    text: v,
                    pos: t.at(k.chars().count() + 1),
                }),
            ),
            None => (t.text, None),
        };
        if seen.contains(&name) {
            return Err(t.error(
                ErrorCode::Syntax,
                format!("Property `{name}` is given twice"),
            ));
        }
        seen.push(name);
        match (name, value) {
            ("emissive", Some(v)) => {
                // No glow is no glow: `emissive=0` is the plain material.
                let s = amount(v, MAX_EMISSIVE, "An emissive strength")?;
                material.emissive = (s > 0.0).then_some(s);
            }
            ("metallic", Some(v)) => material.metallic = Some(amount(v, 1.0, "Metallic")?),
            ("roughness", Some(v)) => material.roughness = Some(amount(v, 1.0, "Roughness")?),
            ("cutout", None) => material.cutout = true,
            ("unlit", None) => material.unlit = true,
            ("double_sided", None) => material.double_sided = true,
            ("emissive" | "metallic" | "roughness", None) => {
                return Err(t.error(
                    ErrorCode::Syntax,
                    format!("`{name}` takes a value, such as `{name}=0.5`"),
                ));
            }
            ("cutout" | "unlit" | "double_sided", Some(_)) => {
                return Err(t.error(ErrorCode::Syntax, format!("`{name}` takes no value")));
            }
            _ => {
                return Err(t.error(
                    ErrorCode::Syntax,
                    format!(
                        "Unknown property `{name}`; expected `emissive=`, `cutout`, `unlit`, `metallic=`, `roughness=` or `double_sided`"
                    ),
                ));
            }
        }
    }
    Ok((key_token, key, material))
}

impl<'a> Parser<'a, '_> {
    /// `material PALETTE` with a `KEY PROPERTY...` line for each key it gives
    /// properties.
    pub(super) fn material(&mut self, node: &Node<'a>) -> Parsed<()> {
        let tokens = &node.line.tokens;
        let palette = *tokens.get(1).ok_or_else(|| {
            tokens[0]
                .end_error("Expected the name of the palette whose keys it describes".to_owned())
        })?;
        check_name(palette)?;
        if let Some(extra) = tokens.get(2) {
            return Err(extra.error(
                ErrorCode::Syntax,
                format!("Unexpected `{}` after the palette's name", extra.text),
            ));
        }
        if node.children.is_empty() {
            return Err(palette.error(
                ErrorCode::Syntax,
                "A material block needs `KEY PROPERTY...` lines, indented under it",
            ));
        }
        let mut keys = Vec::new();
        for child in &node.children {
            match key_line(child) {
                Ok(k) => keys.push(k),
                Err(e) => self.errors.push(e),
            }
        }
        self.materials.push(MaterialDef { palette, keys });
        Ok(())
    }

    /// Gives the resolved palettes, `kept` and found by name through `index`, their
    /// keys' materials. A palette that had errors is passed over without a second
    /// error.
    pub(super) fn resolve_materials(&mut self, kept: &mut [Palette], index: &HashMap<&str, usize>) {
        let defs = std::mem::take(&mut self.materials);
        let written: Vec<&str> = self.palettes.iter().map(|d| d.name.text).collect();
        let mut first: HashMap<(usize, char), crate::Position> = HashMap::new();
        for def in &defs {
            let Some(&i) = index.get(def.palette.text) else {
                if !written.contains(&def.palette.text) {
                    self.errors.push(def.palette.error(
                        ErrorCode::UnknownName,
                        format!("Unknown palette `{}`", def.palette.text),
                    ));
                }
                continue;
            };
            for &(token, key, material) in &def.keys {
                if kept[i].color(key).is_none() {
                    self.errors.push(token.error(
                        ErrorCode::UnknownName,
                        format!("Palette `{}` has no key `{key}`", def.palette.text),
                    ));
                    continue;
                }
                if let Some(&at) = first.get(&(i, key)) {
                    self.errors.push(Error::at(
                        token.pos,
                        ErrorCode::DuplicateName,
                        format!(
                            "Key `{key}` of palette `{}` already has a material, on line {}{}",
                            def.palette.text,
                            at.line,
                            if at.file == token.pos.file {
                                String::new()
                            } else {
                                match self.names.get(at.file as usize).filter(|n| !n.is_empty()) {
                                    Some(file) => format!(" of `{file}`"),
                                    None => " of the text parsed".to_owned(),
                                }
                            }
                        ),
                    ));
                    continue;
                }
                first.insert((i, key), token.pos);
                kept[i].materials.push((key, material));
            }
        }
        // A palette `from=` another has its materials too, for the keys its own
        // blocks leave out: parents first, so that a chain carries them through.
        let mut parent: Vec<Option<usize>> = vec![None; kept.len()];
        for def in &self.palettes {
            if let (Some(&i), Some(from)) = (index.get(def.name.text), def.from) {
                parent[i] = index.get(from.text).copied();
            }
        }
        let depth = |mut i: usize| {
            let mut n = 0;
            while let Some(p) = parent[i] {
                i = p;
                n += 1;
                if n > kept.len() {
                    break;
                }
            }
            n
        };
        let mut order: Vec<usize> = (0..kept.len()).filter(|&i| parent[i].is_some()).collect();
        order.sort_by_key(|&i| depth(i));
        for i in order {
            let Some(p) = parent[i] else { continue };
            let inherited: Vec<(char, Material)> = kept[p]
                .materials
                .iter()
                .filter(|(k, _)| kept[i].material(*k).is_none() && kept[i].color(*k).is_some())
                .copied()
                .collect();
            kept[i].materials.extend(inherited);
        }
    }
}
