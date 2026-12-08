//! Material properties per palette key (#35): what a renderer needs beyond a key's
//! color, kept apart from palettes so that a palette file stays valid in spritebox.

/// The material of a palette key: written into the glb as one glTF material per
/// distinct set of properties, all sampling the palette texture.
///
/// ```
/// let document = meshbox::Document::parse(
///     "palette p\n  y #ffd27a\nmaterial p\n  y emissive=2 unlit\n",
/// )?;
/// let material = document.palette("p").unwrap().material('y').unwrap();
/// assert_eq!(material.emissive(), Some(2.0));
/// assert!(material.unlit());
/// # Ok::<(), meshbox::Error>(())
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Material {
    pub(crate) emissive: Option<f32>,
    pub(crate) cutout: bool,
    pub(crate) unlit: bool,
    pub(crate) metallic: Option<f32>,
    pub(crate) roughness: Option<f32>,
    pub(crate) double_sided: bool,
}

// Its numbers are finite, as the text gives them, so equality is total.
impl Eq for Material {}

impl Material {
    /// `emissive=STRENGTH`: the key glows with its own color, `STRENGTH` times.
    pub fn emissive(&self) -> Option<f32> {
        self.emissive
    }
    /// `cutout`: the key's alpha is a mask at 0.5, its texels drawn whole or not at all.
    pub fn cutout(&self) -> bool {
        self.cutout
    }
    /// `unlit`: the key is drawn with its color, without lighting.
    pub fn unlit(&self) -> bool {
        self.unlit
    }
    /// `metallic=`: 0 to 1 (0 when not given).
    pub fn metallic(&self) -> Option<f32> {
        self.metallic
    }
    /// `roughness=`: 0 to 1 (1 when not given).
    pub fn roughness(&self) -> Option<f32> {
        self.roughness
    }
    /// `double_sided`: both sides of the key's faces are drawn.
    pub fn double_sided(&self) -> bool {
        self.double_sided
    }

    /// How the preview draws the key.
    pub(crate) fn look(&self) -> Look {
        Look {
            glow: self.unlit || self.emissive.is_some_and(|s| s > 0.0),
            cutout: self.cutout,
        }
    }

    /// A short name for the glTF material: its properties as written.
    pub(crate) fn describe(&self) -> String {
        let mut parts = Vec::new();
        if let Some(s) = self.emissive {
            parts.push(format!("emissive={s}"));
        }
        if self.cutout {
            parts.push("cutout".to_owned());
        }
        if self.unlit {
            parts.push("unlit".to_owned());
        }
        if let Some(m) = self.metallic {
            parts.push(format!("metallic={m}"));
        }
        if let Some(r) = self.roughness {
            parts.push(format!("roughness={r}"));
        }
        if self.double_sided {
            parts.push("double_sided".to_owned());
        }
        parts.join(" ")
    }
}

/// How the preview draws a key's faces (#35): what of its material it shows.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Look {
    /// `unlit` or `emissive=`: drawn with the key's own color, unshaded.
    pub glow: bool,
    /// `cutout`: drawn opaque where the key's alpha is at least half, not at all
    /// where it is less.
    pub cutout: bool,
}
