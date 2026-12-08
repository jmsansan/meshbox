//! Preview sheets: each model from the front, the right, the top and a 3/4 view, so
//! that an author, or an assistant, can look at what the text makes and correct it.
//!
//! The views are drawn from the model's rectangles in voxel units, projected with
//! integer matrices: every corner lands on an exact subpixel position, so faces that
//! meet, at a T-junction too, leave no crack, and the model's origin and unit do not
//! change a pixel.

use std::collections::HashMap;

use crate::clip::Clip;
use crate::document::{Document, Entry, Source};
use crate::material::Look;
use crate::mesher::{Quad, quads};
use crate::model::{self, Tri};
use crate::palette::Palette;
use crate::raster::FULL;
use crate::raster::{Canvas, SUBPIXEL, Vertex, blend};
use crate::scatter::Scatter;
use crate::terrain;
use crate::{Color, Error, ErrorCode, Image, Limits, Result, label_font};

/// How a preview sheet is drawn.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreviewOptions {
    /// Pixels per voxel in the front, right and top views, 1 to 32 (default 8). The
    /// 3/4 view is drawn a quarter larger, so that its voxels are as big.
    pub scale: u32,
    /// Thin lines at voxel boundaries on the top view, so that coordinates can be
    /// counted (default on).
    pub grid: bool,
    /// A small cross at each part's pivot (#38), in every view (default off).
    pub pivots: bool,
    /// Ticks between the frames of a clip's strip (#34), 1 to 1048576; `None` (the
    /// default) spreads 8 frames over the clip.
    pub frame_step: Option<u32>,
}

impl Default for PreviewOptions {
    fn default() -> Self {
        Self {
            scale: 8,
            grid: true,
            pivots: false,
            frame_step: None,
        }
    }
}

const BACKGROUND: Color = Color::rgb(0x16, 0x18, 0x1d);
const FRAME: Color = Color::rgb(0x2a, 0x2e, 0x38);
const LABEL: Color = Color::rgb(0xd8, 0xdc, 0xe4);
const GRID: Color = Color::rgba(0, 0, 0, 80);
const MARGIN: u32 = 8;
const GAP: u32 = 8;
const ROW_GAP: u32 = 12;
const LABEL_GAP: u32 = 4;

/// The four views, in the order drawn.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum View {
    /// From +Z looking toward -Z: X right, Y up.
    Front,
    /// From +X looking toward -X: -Z right, Y up.
    Right,
    /// From +Y looking down: X right, +Z down, as the text's levels are written.
    Top,
    /// From the front, right and above, as an isometric camera sees it.
    Iso,
}

const VIEWS: [View; 4] = [View::Front, View::Right, View::Top, View::Iso];

/// The isometric camera's right and up directions, `(√2/2, 0, -√2/2)` and
/// `(-√6/6, √6/3, -√6/6)`, as constants: no platform math function is involved.
const ISO_RIGHT: f32 = 0.707_106_77;
const ISO_UP_SIDE: f32 = 0.408_248_28;
const ISO_UP: f32 = 0.816_496_6;
/// The light's direction, toward the light: from above, the front and the right, so
/// that the top is brightest and the front and right sides differ.
const LIGHT: [f32; 3] = [0.399_501, 0.799_002, 0.449_439];
const AMBIENT: f32 = 0.45;
const DIFFUSE: f32 = 0.55;
/// Depth steps per voxel: interpolated depths keep 1/65536 of a voxel, so faces a
/// fraction of a voxel apart never tie.
const DEPTH: i64 = 1 << 16;

/// One view laid out: a projection of model units to subpixels, rounded once per
/// corner, so that the voxel corners of a voxel model land exactly and the shared
/// corners of a model's faces land on the same subpixel.
struct Frame {
    view: View,
    width: u32,
    height: u32,
    /// Subpixels per unit along the projection's directions.
    step: [i64; 3],
    /// What is subtracted so that the model's box starts at (0, 0).
    offset: [i64; 2],
}

impl Frame {
    /// The view of the box from `min` to `max`, in units.
    fn new(view: View, min: [f32; 3], max: [f32; 3], scale: u32) -> Frame {
        let s = scale as i64 * SUBPIXEL;
        // The isometric view is a quarter larger; its steps are rounded once, to
        // whole subpixels, so that every voxel corner projects exactly.
        let iso = |f: f32| (f * scale as f32 * 1.25 * SUBPIXEL as f32).round() as i64;
        let step = match view {
            View::Iso => [iso(ISO_RIGHT), iso(ISO_UP_SIDE), iso(ISO_UP)],
            _ => [s, s, s],
        };
        let mut frame = Frame {
            view,
            width: 1,
            height: 1,
            step,
            offset: [0, 0],
        };
        let corners = [0, 1, 2, 3, 4, 5, 6, 7].map(|i| {
            let pick = |axis: usize, bit: usize| {
                if i >> bit & 1 == 0 {
                    min[axis]
                } else {
                    max[axis]
                }
            };
            frame.project([pick(0, 0), pick(1, 1), pick(2, 2)])
        });
        let low = |i: usize| corners.iter().map(|c| c[i]).min().unwrap_or(0);
        let high = |i: usize| corners.iter().map(|c| c[i]).max().unwrap_or(0);
        frame.offset = [low(0), low(1)];
        let side = |span: i64| {
            let pixels = span.div_euclid(SUBPIXEL) + i64::from(span % SUBPIXEL != 0);
            pixels.clamp(1, u32::MAX as i64) as u32
        };
        frame.width = side(high(0).saturating_sub(low(0)));
        frame.height = side(high(1).saturating_sub(low(1)));
        frame
    }

    /// `(x right, y down, depth toward the viewer)` of a point in units, before the
    /// offset. Whole units give exact integers.
    fn project(&self, c: [f32; 3]) -> Vertex {
        let [a, b, e] = self.step.map(|s| s as f64);
        let [x, y, z] = c.map(f64::from);
        let d = DEPTH as f64;
        let p = match self.view {
            View::Front => [x * a, -y * a, z * d],
            View::Right => [-z * a, -y * a, x * d],
            View::Top => [x * a, z * a, y * d],
            View::Iso => [(x - z) * a, (x + z) * b - y * e, (x + y + z) * d],
        };
        p.map(|v| v.round() as i64)
    }

    fn vertex(&self, c: [f32; 3]) -> Vertex {
        let p = self.project(c);
        [p[0] - self.offset[0], p[1] - self.offset[1], p[2]]
    }

    /// Whether a face whose normal is `axis`, `positive` or not, faces the camera.
    fn faces(&self, axis: usize, positive: bool) -> bool {
        match self.view {
            View::Front => axis == 2 && positive,
            View::Right => axis == 0 && positive,
            View::Top => axis == 1 && positive,
            View::Iso => positive,
        }
    }

    /// Whether a face with unit normal `n` faces the camera.
    fn facing(&self, n: [f32; 3]) -> bool {
        match self.view {
            View::Front => n[2] > 0.0,
            View::Right => n[0] > 0.0,
            View::Top => n[1] > 0.0,
            View::Iso => n[0] + n[1] + n[2] > 0.0,
        }
    }
}

/// How much light reaches a face with unit normal `n`, from 0 to 1.
fn diffuse(n: [f32; 3]) -> f32 {
    (n[0] * LIGHT[0] + n[1] * LIGHT[1] + n[2] * LIGHT[2]).max(0.0)
}

fn lit(color: Color, diffuse: f32) -> Color {
    let light = AMBIENT + DIFFUSE * diffuse;
    let factor = (light * 256.0).round() as u32;
    let lit = |c: u8| ((c as u32 * factor + 128) >> 8).min(255) as u8;
    Color::rgba(lit(color.r), lit(color.g), lit(color.b), color.a)
}

/// A triangle in units with its lit color, and the shade of ambient occlusion at each
/// corner in 1/256 (#36).
type Lit = ([[f32; 3]; 3], Color, [u16; 3]);

/// How much of the light an occlusion level, 0 to 3, leaves in the preview, in 1/256:
/// from 55% in a crease to all of it in the open.
const AO_SHADE: [u16; 4] = [141, 179, 218, FULL];

/// A view's triangles, lit: the opaque ones and the translucent ones.
#[derive(Default)]
struct Sides {
    opaque: Vec<Lit>,
    clear: Vec<Lit>,
}

impl Sides {
    /// Adds a face of `color`, `translucent` or not, that `light` of the light
    /// reaches, drawn as its key's material shows (#35): a glowing key with its own
    /// color, unshaded, and a cutout key opaque where its alpha is at least half (as
    /// glTF's mask at 0.5) and not at all where it is less.
    /// Ambient occlusion `ao` (levels 0 to 3 at each corner) darkens it but for a
    /// glowing key.
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        corners: [[f32; 3]; 3],
        color: Color,
        light: f32,
        look: Look,
        translucent: bool,
        ao: [u8; 3],
    ) {
        let mut color = if look.glow { color } else { lit(color, light) };
        let shade = if look.glow {
            [FULL; 3]
        } else {
            ao.map(|l| AO_SHADE[l.min(3) as usize])
        };
        let mut translucent = translucent;
        if look.cutout {
            if color.a < 128 {
                return;
            }
            color.a = 255;
            translucent = false;
        }
        if translucent {
            self.clear.push((corners, color, shade));
        } else {
            self.opaque.push((corners, color, shade));
        }
    }

    /// Adds the triangles of `tris` that face `frame`'s camera.
    fn triangles(&mut self, frame: &Frame, tris: &[Tri], translucent: bool) {
        for t in tris.iter().filter(|t| frame.facing(t.normal)) {
            self.push(
                t.corners,
                t.color,
                diffuse(t.normal),
                t.look,
                translucent,
                t.ao,
            );
        }
    }

    /// Adds the triangles of a voxel model's rectangles `quads` that face `frame`'s
    /// camera.
    fn quads(&mut self, frame: &Frame, quads: &[Quad], palette: &Palette, translucent: bool) {
        for q in quads.iter().filter(|q| frame.faces(q.axis, q.positive)) {
            let (c, look) = palette
                .keys
                .get(q.cell as usize - 1)
                .map_or((Color::TRANSPARENT, Look::default()), |&(k, c)| {
                    (c, palette.look(k))
                });
            let mut n = [0.0; 3];
            n[q.axis] = if q.positive { 1.0 } else { -1.0 };
            let v = q.corners.map(|c| c.map(|v| v as f32));
            for t in q.triangles() {
                self.push(
                    t.map(|k| v[k]),
                    c,
                    diffuse(n),
                    look,
                    translucent,
                    t.map(|k| q.ao[k]),
                );
            }
        }
    }

    /// Draws them.
    fn render(&self, frame: &Frame, limits: &Limits) -> Result<Image> {
        render(frame, &self.opaque, &self.clear, limits)
    }
}

/// Draws one view of a model's triangles into a new image: `opaque` first, then
/// `clear` blended at each pixel from the farthest to the nearest.
fn render(frame: &Frame, opaque: &[Lit], clear: &[Lit], limits: &Limits) -> Result<Image> {
    let mut image = Image::new_with(frame.width, frame.height, limits)?;
    image.fill_rect(0, 0, frame.width, frame.height, FRAME);
    let mut canvas = Canvas::new(image).ok_or_else(|| {
        Error::new(
            ErrorCode::LimitExceeded,
            format!(
                "A view of {}x{} pixels needs a depth buffer larger than this platform can hold",
                frame.width, frame.height
            ),
        )
    })?;
    for (t, color, shade) in opaque {
        canvas.opaque(t.map(|c| frame.vertex(c)), *color, *shade);
    }
    // Translucent layers are bounded like the pixels of an image, and never past what
    // the platform can allocate, so that deep stacks of glass cannot exhaust memory.
    let max_fragments = usize::try_from(limits.max_image_pixels)
        .unwrap_or(usize::MAX)
        .min(isize::MAX as usize / (2 * std::mem::size_of::<crate::raster::Fragment>()));
    let mut fragments = Vec::new();
    for (t, color, shade) in clear {
        if !canvas.fragments(
            t.map(|c| frame.vertex(c)),
            *color,
            *shade,
            &mut fragments,
            max_fragments,
        ) {
            return Err(Error::new(
                ErrorCode::LimitExceeded,
                format!(
                    "A view has more translucent fragments than the limit of {} pixels",
                    limits.max_image_pixels
                ),
            ));
        }
    }
    canvas.blend_fragments(fragments);
    Ok(canvas.image)
}

/// A size in units as the label shows it: whole, or with up to two decimals.
fn extent(v: f32) -> String {
    let text = format!("{v:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// What a row of the sheet draws: a model's box in units, its label and its triangles.
struct Row<'a> {
    min: [f32; 3],
    max: [f32; 3],
    label: String,
    model: Source<'a>,
    entry: Entry,
}

fn too_many(name: &str, limits: &Limits) -> Error {
    Error::new(
        ErrorCode::LimitExceeded,
        format!(
            "Model `{name}` meshes to more triangles than the limit of {}",
            limits.max_triangles
        ),
    )
}

/// The row of the model `entry`: its box in units and its label.
fn row(doc: &Document, entry: Entry) -> Row<'_> {
    let model = doc.source(entry);
    match model {
        Source::Voxels(m) => Row {
            min: [0.0; 3],
            max: [m.size[0] as f32, m.size[2] as f32, m.size[1] as f32],
            label: format!("{} {}x{}x{}", m.name, m.size[0], m.size[1], m.size[2]),
            model,
            entry,
        },
        Source::Shapes(m) => {
            let (min, max) = m.bounds();
            let label = format!(
                "{} {}x{}x{}",
                m.name,
                extent(max[0] - min[0]),
                extent(max[2] - min[2]),
                extent(max[1] - min[1])
            );
            Row {
                min,
                max,
                label,
                model,
                entry,
            }
        }
        Source::Terrain(t) => {
            let (min, max) = terrain::preview_box(t);
            Row {
                min,
                max,
                label: format!("{} {}x{}", t.name, t.size[0], t.size[1]),
                model,
                entry,
            }
        }
    }
}

/// A model's faces, made once for all its views: a voxel model's rectangles, or the
/// triangles of any other.
enum Faces {
    Quads(Vec<Quad>, Vec<Quad>),
    Triangles(Vec<Tri>, Vec<Tri>),
}

fn faces(doc: &Document, row: &Row, limits: &Limits) -> Result<Faces> {
    match row.model {
        Source::Voxels(m) => {
            let palette = &doc.palettes[m.palette];
            let (opaque, clear, _) = quads(m, palette, limits.max_triangles / 2)
                .ok_or_else(|| too_many(&m.name, limits))?;
            Ok(Faces::Quads(opaque, clear))
        }
        Source::Shapes(_) | Source::Terrain(_) => {
            let (opaque, clear) = model::triangles(doc, row.entry, limits.max_triangles)
                .ok_or_else(|| too_many(row.model.name(), limits))?;
            Ok(Faces::Triangles(opaque, clear))
        }
    }
}

/// One view of a row's faces.
fn view(
    doc: &Document,
    row: &Row,
    faces: &Faces,
    frame: &Frame,
    options: &PreviewOptions,
    limits: &Limits,
) -> Result<Image> {
    let mut sides = Sides::default();
    match (row.model, faces) {
        (Source::Voxels(m), Faces::Quads(o, c)) => {
            let palette = &doc.palettes[m.palette];
            sides.quads(frame, o, palette, false);
            sides.quads(frame, c, palette, true);
        }
        (_, Faces::Triangles(o, c)) => {
            sides.triangles(frame, o, false);
            sides.triangles(frame, c, true);
        }
        _ => {}
    }
    let mut image = sides.render(frame, limits)?;
    if frame.view == View::Top && options.grid {
        grid(&mut image, row.min, row.max, options.scale);
    }
    if options.pivots {
        for p in model::pivots(doc, row.entry) {
            let [x, y, _] = frame.vertex(p);
            cross(&mut image, x.div_euclid(SUBPIXEL), y.div_euclid(SUBPIXEL));
        }
    }
    Ok(image)
}

/// The color of a pivot's cross, and of its outline.
const PIVOT: Color = Color::rgb(0xff, 0x3d, 0xf0);
const PIVOT_EDGE: Color = Color::rgb(0x10, 0x10, 0x14);

/// A cross 7 pixels wide at `(x, y)`, outlined, clipped to the image.
fn cross(image: &mut Image, x: i64, y: i64) {
    let (w, h) = (i64::from(image.width()), i64::from(image.height()));
    let mut put = |dx: i64, dy: i64, color: Color| {
        let (px, py) = (x + dx, y + dy);
        if (0..w).contains(&px) && (0..h).contains(&py) {
            image.set_pixel(px as u32, py as u32, color);
        }
    };
    for d in -4..=4i64 {
        for o in [-1, 1] {
            put(d, o, PIVOT_EDGE);
            put(o, d, PIVOT_EDGE);
        }
    }
    for d in -3..=3i64 {
        put(d, 0, PIVOT);
        put(0, d, PIVOT);
    }
}

pub(crate) fn check_scale(options: &PreviewOptions) -> Result<()> {
    if !(1..=32).contains(&options.scale) {
        return Err(Error::new(
            ErrorCode::InvalidArgument,
            format!("A preview's scale is 1 to 32, not {}", options.scale),
        ));
    }
    if let Some(step) = options.frame_step.filter(|s| !(1..=1 << 20).contains(s)) {
        return Err(Error::new(
            ErrorCode::InvalidArgument,
            format!("A strip's frame step is 1 to 1048576 ticks, not {step}"),
        ));
    }
    Ok(())
}

/// The preview sheet of `models`: a row per model, its name above four views; then a
/// row per scene, its label above its 3/4 view.
pub(crate) fn sheet(
    doc: &Document,
    models: &[Entry],
    scenes: &[Scene],
    options: &PreviewOptions,
    limits: &Limits,
) -> Result<Image> {
    check_scale(options)?;
    let mut rows = Vec::new();
    let (mut width, mut height) = (2 * MARGIN, MARGIN);
    for &entry in models {
        let row = row(doc, entry);
        let frames = VIEWS.map(|v| Frame::new(v, row.min, row.max, options.scale));
        // Each view is within the image limits before anything is drawn.
        for f in &frames {
            limits.check_image(f.width, f.height)?;
        }
        let views_width = frames
            .iter()
            .fold(GAP * 3, |sum, f| sum.saturating_add(f.width));
        let row_width = views_width.max(label_font::width(&row.label));
        let row_height = (label_font::HEIGHT + LABEL_GAP)
            .saturating_add(frames.iter().map(|f| f.height).max().unwrap_or(1));
        width = width.max(row_width.saturating_add(2 * MARGIN));
        height = height.saturating_add(row_height.saturating_add(ROW_GAP));
        rows.push((row, frames, row_height));
    }
    let mut scene_rows = Vec::new();
    for scene in scenes {
        let frame = scene_frame(scene, options);
        limits.check_image(frame.width, frame.height)?;
        let row_width = frame.width.max(label_font::width(&scene.label));
        let row_height = (label_font::HEIGHT + LABEL_GAP).saturating_add(frame.height);
        width = width.max(row_width.saturating_add(2 * MARGIN));
        height = height.saturating_add(row_height.saturating_add(ROW_GAP));
        scene_rows.push((scene, frame, row_height));
    }
    // A strip for each clip of a model drawn, after the scenes; their frames pose at
    // most `max_triangles` triangles together.
    let mut strip_rows = Vec::new();
    let mut budget = StripBudget::new(limits);
    for clip in doc.clips() {
        let drawn = doc.find(clip.model()).is_ok_and(|e| models.contains(&e));
        if !drawn {
            continue;
        }
        let (strip, frame, row_width, row_height) =
            strip_row(doc, clip, options, limits, &mut budget, (width, height))?;
        width = width.max(row_width.saturating_add(2 * MARGIN));
        height = height.saturating_add(row_height.saturating_add(ROW_GAP));
        strip_rows.push((strip, frame, row_height));
    }
    let height = if rows.is_empty() && scene_rows.is_empty() && strip_rows.is_empty() {
        2 * MARGIN
    } else {
        height - ROW_GAP + MARGIN
    };
    let mut sheet = Image::new_with(width, height, limits)?;
    sheet.fill_rect(0, 0, width, height, BACKGROUND);
    let mut y = MARGIN;
    for (row, frames, row_height) in rows {
        label_font::draw(&mut sheet, MARGIN, y, &row.label, LABEL);
        let mut x = MARGIN;
        let top = y + label_font::HEIGHT + LABEL_GAP;
        let faces = faces(doc, &row, limits)?;
        for frame in &frames {
            let image = view(doc, &row, &faces, frame, options, limits)?;
            copy(&mut sheet, &image, x, top);
            x += frame.width + GAP;
        }
        y += row_height + ROW_GAP;
    }
    for (scene, frame, row_height) in scene_rows {
        label_font::draw(&mut sheet, MARGIN, y, &scene.label, LABEL);
        let image = scene_view(doc, scene, &frame, limits)?;
        copy(
            &mut sheet,
            &image,
            MARGIN,
            y + label_font::HEIGHT + LABEL_GAP,
        );
        y += row_height + ROW_GAP;
    }
    for (strip, frame, row_height) in strip_rows {
        draw_strip(doc, &mut sheet, &strip, &frame, y, limits)?;
        y += row_height + ROW_GAP;
    }
    Ok(sheet)
}

/// A grid sheet of `models`, `columns` a row: each model's name above its 3/4 view,
/// every cell as large as the largest.
pub(crate) fn grid_sheet(
    doc: &Document,
    models: &[Entry],
    columns: u32,
    options: &PreviewOptions,
    limits: &Limits,
) -> Result<Image> {
    check_scale(options)?;
    let columns = columns.max(1);
    let mut cells = Vec::new();
    let (mut cell_w, mut cell_h) = (1u32, 1u32);
    for &entry in models {
        let row = row(doc, entry);
        let frame = Frame::new(View::Iso, row.min, row.max, options.scale);
        limits.check_image(frame.width, frame.height)?;
        cell_w = cell_w.max(frame.width).max(label_font::width(&row.label));
        cell_h = cell_h.max((label_font::HEIGHT + LABEL_GAP).saturating_add(frame.height));
        cells.push((row, frame));
    }
    let count = cells.len() as u32;
    let rows = count.div_ceil(columns);
    let used = columns.min(count);
    let width = (2 * MARGIN).saturating_add(
        used.saturating_mul(cell_w)
            .saturating_add(used.saturating_sub(1).saturating_mul(GAP)),
    );
    let height = (2 * MARGIN).saturating_add(
        rows.saturating_mul(cell_h)
            .saturating_add(rows.saturating_sub(1).saturating_mul(ROW_GAP)),
    );
    let mut sheet = Image::new_with(width, height, limits)?;
    sheet.fill_rect(0, 0, width, height, BACKGROUND);
    for (i, (row, frame)) in cells.into_iter().enumerate() {
        let (c, r) = (i as u32 % columns, i as u32 / columns);
        let x = MARGIN + c * (cell_w + GAP);
        let y = MARGIN + r * (cell_h + ROW_GAP);
        label_font::draw(&mut sheet, x, y, &row.label, LABEL);
        let faces = faces(doc, &row, limits)?;
        let image = view(doc, &row, &faces, &frame, options, limits)?;
        copy(&mut sheet, &image, x, y + label_font::HEIGHT + LABEL_GAP);
    }
    Ok(sheet)
}

/// Darkens the pixels on whole-unit lines of a top view of the box from `min` to
/// `max`, each pixel once.
fn grid(view: &mut Image, min: [f32; 3], max: [f32; 3], scale: u32) {
    let lines = |lo: f32, hi: f32, size: u32| -> Vec<u32> {
        let first = lo.ceil() as i64;
        let last = hi.floor() as i64;
        let mut lines: Vec<u32> = (first..=last)
            .map(|k| {
                let at = ((k as f64 - lo as f64) * scale as f64).round() as i64;
                (at.max(0) as u32).min(size - 1)
            })
            .collect();
        lines.dedup();
        lines
    };
    let columns = lines(min[0], max[0], view.width());
    let rows = lines(min[2], max[2], view.height());
    for y in 0..view.height() {
        for x in 0..view.width() {
            if columns.binary_search(&x).is_ok() || rows.binary_search(&y).is_ok() {
                if let Some(under) = view.pixel(x, y) {
                    view.set_pixel(x, y, blend(under, GRID));
                }
            }
        }
    }
}

fn copy(sheet: &mut Image, view: &Image, x: u32, y: u32) {
    for vy in 0..view.height() {
        for vx in 0..view.width() {
            if let Some(c) = view.pixel(vx, vy) {
                sheet.set_pixel(x + vx, y + vy, c);
            }
        }
    }
}

/// The most frames a clip's strip draws.
pub(crate) const MAX_FRAMES: usize = 32;

/// The ticks a clip's strip draws: every `frame_step` ticks from 0, or 8 frames
/// spread over the clip. A `once` clip's strip ends on its last tick; a `loop`
/// clip's stops before its length, which shows tick 0 again. At most
/// [`MAX_FRAMES`].
pub(crate) fn strip_ticks(clip: &Clip, frame_step: Option<u32>) -> Vec<u32> {
    let length = clip.length();
    let end = if clip.looping() {
        length.saturating_sub(1)
    } else {
        length
    };
    let mut ticks: Vec<u32> = match frame_step {
        Some(step) => (0..=end)
            .step_by(step.max(1) as usize)
            .take(MAX_FRAMES)
            .collect(),
        None => {
            let parts = if clip.looping() { 8 } else { 7 };
            (0..8u64)
                .map(|i| (i * u64::from(length) / parts) as u32)
                .filter(|&t| t <= end)
                .collect()
        }
    };
    ticks.dedup();
    ticks
}

/// A clip's strip planned: its label, model and ticks, the box around the model at
/// every tick drawn, in the model's units, and whether its frames are drawn.
struct Strip<'a> {
    clip: &'a Clip,
    entry: Entry,
    label: String,
    ticks: Vec<u32>,
    min: [f32; 3],
    max: [f32; 3],
    fits: bool,
}

/// The posed triangles of `clip`'s model at `tick`.
fn strip_triangles(
    doc: &Document,
    clip: &Clip,
    entry: Entry,
    tick: u32,
    limits: &Limits,
) -> Result<(Vec<Tri>, Vec<Tri>)> {
    model::posed_triangles(
        doc,
        entry,
        &clip.sample(u64::from(tick)),
        limits.max_triangles,
    )
    .ok_or_else(|| too_many(clip.model(), limits))
}

/// What the strips of a sheet may cost: the triangles their frames pose together, at
/// most `max_triangles` with the parts walked, and each model's cost, counted once.
struct StripBudget {
    left: u64,
    counts: HashMap<Entry, Option<u64>>,
}

impl StripBudget {
    fn new(limits: &Limits) -> StripBudget {
        StripBudget {
            left: limits.max_triangles,
            counts: HashMap::new(),
        }
    }
}

/// The ticks, label and box at rest of `clip`'s strip, before it is posed.
fn strip_plan<'a>(
    doc: &'a Document,
    clip: &'a Clip,
    options: &PreviewOptions,
) -> Result<Strip<'a>> {
    let entry = doc.find(clip.model())?;
    let row = row(doc, entry);
    Ok(Strip {
        clip,
        entry,
        label: format!(
            "{} {} {} ticks {}",
            clip.name(),
            clip.model(),
            clip.length(),
            if clip.looping() { "loop" } else { "once" }
        ),
        ticks: strip_ticks(clip, options.frame_step),
        min: row.min,
        max: row.max,
        fits: false,
    })
}

/// Poses `strip` at each of its ticks for its box, when its frames fit in `budget`:
/// when they do not, it is drawn as its label alone, which says so.
fn strip_pose(
    doc: &Document,
    strip: &mut Strip,
    budget: &mut StripBudget,
    limits: &Limits,
) -> Result<()> {
    // A frame costs its triangles and the parts it walks: the glb's nodes, each of
    // which it visits once.
    let count = *budget.counts.entry(strip.entry).or_insert_with(|| {
        let nodes = model::Graph::new(doc, &[strip.entry])
            .ok()
            .map(|g| g.node_count(strip.entry) as u64)?;
        let triangles = model::triangle_count(doc, strip.entry, limits.max_triangles)?;
        Some(triangles.saturating_add(nodes).saturating_add(1))
    });
    let cost = count.map(|c| c.saturating_mul(strip.ticks.len() as u64));
    match cost {
        Some(cost) if cost <= budget.left => budget.left -= cost,
        _ => {
            strip.label.push_str(" too many triangles to draw");
            return Ok(());
        }
    }
    strip.fits = true;
    for &tick in &strip.ticks {
        let (o, c) = strip_triangles(doc, strip.clip, strip.entry, tick, limits)?;
        for p in o.iter().chain(&c).flat_map(|t| t.corners) {
            strip.min = [0, 1, 2].map(|i| strip.min[i].min(p[i]));
            strip.max = [0, 1, 2].map(|i| strip.max[i].max(p[i]));
        }
    }
    Ok(())
}

/// The width of each of `strip`'s cells: its frame, or its widest tick label.
fn strip_cell(strip: &Strip, frame: &Frame) -> u32 {
    strip
        .ticks
        .iter()
        .map(|t| label_font::width(&t.to_string()))
        .fold(frame.width, u32::max)
}

/// The width and height of `strip`'s frames drawn side by side, each under its tick:
/// nothing when they are not drawn.
fn strip_size(strip: &Strip, frame: &Frame) -> (u32, u32) {
    if !strip.fits {
        return (0, 0);
    }
    let n = strip.ticks.len() as u32;
    let width = strip_cell(strip, frame)
        .saturating_mul(n)
        .saturating_add(GAP * n.saturating_sub(1));
    (
        width.max(1),
        (label_font::HEIGHT + LABEL_GAP).saturating_add(frame.height),
    )
}

/// The width and height of `strip`'s row: its label above its frames.
fn strip_row_size(strip: &Strip, frame: &Frame) -> (u32, u32) {
    let (w, h) = strip_size(strip, frame);
    let height = if h == 0 {
        label_font::HEIGHT
    } else {
        (label_font::HEIGHT + LABEL_GAP).saturating_add(h)
    };
    (w.max(label_font::width(&strip.label)), height)
}

/// `strip`'s frames: its model's 3/4 view at each tick, side by side in one box, each
/// under its tick.
fn strip_image(doc: &Document, strip: &Strip, frame: &Frame, limits: &Limits) -> Result<Image> {
    let (width, height) = strip_size(strip, frame);
    limits.check_image(width, height)?;
    let mut image = Image::new_with(width, height, limits)?;
    image.fill_rect(0, 0, width, height, BACKGROUND);
    let cell = strip_cell(strip, frame);
    let mut x = 0;
    for &tick in &strip.ticks {
        label_font::draw(&mut image, x, 0, &tick.to_string(), LABEL);
        let (o, c) = strip_triangles(doc, strip.clip, strip.entry, tick, limits)?;
        let mut sides = Sides::default();
        sides.triangles(frame, &o, false);
        sides.triangles(frame, &c, true);
        let view = sides.render(frame, limits)?;
        copy(&mut image, &view, x, label_font::HEIGHT + LABEL_GAP);
        x += cell + GAP;
    }
    Ok(image)
}

fn strip_frame(min: [f32; 3], max: [f32; 3], options: &PreviewOptions) -> Frame {
    Frame::new(View::Iso, min, max, options.scale)
}

/// Plans the strip of `clip` within a sheet already `width` by `height`: its size is
/// checked against `limits` at rest, before any frame is posed, then posed within
/// `budget`. Returns it with its frame, and the width and height of its row.
fn strip_row<'a>(
    doc: &'a Document,
    clip: &'a Clip,
    options: &PreviewOptions,
    limits: &Limits,
    budget: &mut StripBudget,
    (width, height): (u32, u32),
) -> Result<(Strip<'a>, Frame, u32, u32)> {
    let mut strip = strip_plan(doc, clip, options)?;
    // At rest, the strip is as large as it can be smaller than posed.
    let rest = strip_frame(strip.min, strip.max, options);
    limits.check_image(rest.width, rest.height)?;
    strip.fits = true;
    let (w, h) = strip_row_size(&strip, &rest);
    limits.check_image(
        width.max(w.saturating_add(2 * MARGIN)),
        height.saturating_add(h),
    )?;
    strip.fits = false;
    strip_pose(doc, &mut strip, budget, limits)?;
    let frame = strip_frame(strip.min, strip.max, options);
    limits.check_image(frame.width, frame.height)?;
    let (w, h) = strip_row_size(&strip, &frame);
    Ok((strip, frame, w, h))
}

/// Draws a planned strip's row at `y`: its label above its frames.
fn draw_strip(
    doc: &Document,
    sheet: &mut Image,
    strip: &Strip,
    frame: &Frame,
    y: u32,
    limits: &Limits,
) -> Result<()> {
    label_font::draw(sheet, MARGIN, y, &strip.label, LABEL);
    if strip.fits {
        let image = strip_image(doc, strip, frame, limits)?;
        copy(sheet, &image, MARGIN, y + label_font::HEIGHT + LABEL_GAP);
    }
    Ok(())
}

/// The strip of `clip` alone: its label above its frames. Its frames pose at most
/// `max_triangles` triangles together.
pub(crate) fn clip_sheet(
    doc: &Document,
    clip: &Clip,
    options: &PreviewOptions,
    limits: &Limits,
) -> Result<Image> {
    check_scale(options)?;
    let mut budget = StripBudget::new(limits);
    let (strip, frame, w, h) = strip_row(
        doc,
        clip,
        options,
        limits,
        &mut budget,
        (2 * MARGIN, 2 * MARGIN),
    )?;
    if !strip.fits {
        return Err(Error::new(
            ErrorCode::LimitExceeded,
            format!(
                "The strip of clip `{}` poses more triangles than the limit of {}",
                clip.name(),
                limits.max_triangles
            ),
        ));
    }
    let width = w.saturating_add(2 * MARGIN);
    let height = h.saturating_add(2 * MARGIN);
    let mut sheet = Image::new_with(width, height, limits)?;
    sheet.fill_rect(0, 0, width, height, BACKGROUND);
    draw_strip(doc, &mut sheet, &strip, &frame, MARGIN, limits)?;
    Ok(sheet)
}

/// A scatter's scene planned: its label and box in the terrain's units, and whether
/// its instances fit within `max_triangles`. Its triangles are made when it is drawn,
/// one scene at a time.
pub(crate) struct Scene<'a> {
    scatter: &'a Scatter,
    label: String,
    min: [f32; 3],
    max: [f32; 3],
    instances: bool,
}

impl Scene<'_> {
    /// Whether its instances fit within `max_triangles`; when they do not, a sheet
    /// draws the terrain alone.
    pub(crate) fn fits(&self) -> bool {
        self.instances
    }
}

/// Visits the triangles of `scatter`'s scene in the terrain's units, opaque or not:
/// the terrain's, then with `instances` each instance's, scaled, turned about Y and
/// moved onto the terrain. Returns whether the instances were visited: not when the
/// scene would have more than `max_triangles`, counted before any is visited.
fn visit_scene(
    doc: &Document,
    scatter: &Scatter,
    limits: &Limits,
    instances: bool,
    f: &mut dyn FnMut(&Tri, bool),
) -> Result<bool> {
    let max = limits.max_triangles;
    let ground = doc.find(scatter.terrain())?;
    let (at, cell) = model::placement(doc, ground);
    let (opaque, clear) =
        model::triangles(doc, ground, max).ok_or_else(|| too_many(scatter.terrain(), limits))?;
    let mut count = (opaque.len() + clear.len()) as u64;
    opaque.iter().for_each(|t| f(t, false));
    clear.iter().for_each(|t| f(t, true));
    drop((opaque, clear));
    if !instances {
        return Ok(false);
    }
    // Each model's triangles, counted for all its instances before any is visited;
    // together they are fewer than the limit.
    let made = doc.scatter_variants(scatter, limits)?;
    let mut models = Vec::with_capacity(scatter.groups().len());
    for g in scatter.groups() {
        let from = doc.group_document(&made, g);
        let entry = from.find(g.model())?;
        let Some((o, c)) = model::triangles(from, entry, max) else {
            return Ok(false);
        };
        let each = (o.len() + c.len()) as u64;
        count = count.saturating_add(each.saturating_mul(g.instances().len() as u64));
        if count > max {
            return Ok(false);
        }
        models.push((model::placement(from, entry), o, c));
    }
    for (g, ((origin, unit), o, c)) in scatter.groups().iter().zip(&models) {
        for i in g.instances() {
            // A turn about Y, `[0, sin θ/2, 0, cos θ/2]`: cos θ and sin θ, turning +X
            // toward -Z as glTF does.
            let [_, qy, _, qw] = i.rotation;
            let (cos, sin) = (qw * qw - qy * qy, 2.0 * qw * qy);
            let turn = |v: [f32; 3]| [cos * v[0] + sin * v[2], v[1], cos * v[2] - sin * v[0]];
            // The model's units to the terrain's, scaled.
            let k = unit * i.scale / cell;
            let place = |t: &Tri| Tri {
                corners: t.corners.map(|q| {
                    let local = turn([0, 1, 2].map(|a| (q[a] - origin[a]) * k));
                    [0, 1, 2].map(|a| at[a] + i.translation[a] / cell + local[a])
                }),
                normal: turn(t.normal),
                color: t.color,
                look: t.look,
                ao: t.ao,
            };
            o.iter().for_each(|t| f(&place(t), false));
            c.iter().for_each(|t| f(&place(t), true));
        }
    }
    Ok(true)
}

/// Plans the scene of `scatter`: its box, and whether its instances fit.
pub(crate) fn scene<'a>(
    doc: &Document,
    scatter: &'a Scatter,
    limits: &Limits,
) -> Result<Scene<'a>> {
    let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
    let instances = visit_scene(doc, scatter, limits, true, &mut |t, _| {
        for q in t.corners {
            for a in 0..3 {
                min[a] = min[a].min(q[a]);
                max[a] = max[a].max(q[a]);
            }
        }
    })?;
    if !instances {
        // The box of the terrain alone.
        (min, max) = ([f32::MAX; 3], [f32::MIN; 3]);
        visit_scene(doc, scatter, limits, false, &mut |t, _| {
            for q in t.corners {
                for a in 0..3 {
                    min[a] = min[a].min(q[a]);
                    max[a] = max[a].max(q[a]);
                }
            }
        })?;
    }
    if min[0] > max[0] {
        (min, max) = ([0.0; 3], [0.0; 3]);
    }
    let count = scatter.instance_count();
    let label = if instances {
        format!(
            "{} on {}: {count} instances",
            scatter.name(),
            scatter.terrain()
        )
    } else {
        format!(
            "{} on {}: {count} instances (not drawn: over the triangle limit)",
            scatter.name(),
            scatter.terrain()
        )
    };
    Ok(Scene {
        scatter,
        label,
        min,
        max,
        instances,
    })
}

/// A scene's frame: its 3/4 view.
fn scene_frame(scene: &Scene, options: &PreviewOptions) -> Frame {
    Frame::new(View::Iso, scene.min, scene.max, options.scale)
}

/// A scene's 3/4 view, its triangles made now.
fn scene_view(doc: &Document, scene: &Scene, frame: &Frame, limits: &Limits) -> Result<Image> {
    let mut sides = Sides::default();
    visit_scene(
        doc,
        scene.scatter,
        limits,
        scene.instances,
        &mut |t, translucent| {
            if frame.facing(t.normal) {
                sides.push(
                    t.corners,
                    t.color,
                    diffuse(t.normal),
                    t.look,
                    translucent,
                    t.ao,
                );
            }
        },
    )?;
    sides.render(frame, limits)
}

/// A scene alone: its label above its 3/4 view.
pub(crate) fn scene_sheet(
    doc: &Document,
    scene: &Scene,
    options: &PreviewOptions,
    limits: &Limits,
) -> Result<Image> {
    let frame = scene_frame(scene, options);
    limits.check_image(frame.width, frame.height)?;
    let width = (2 * MARGIN).saturating_add(frame.width.max(label_font::width(&scene.label)));
    let height = (2 * MARGIN + label_font::HEIGHT + LABEL_GAP).saturating_add(frame.height);
    let mut sheet = Image::new_with(width, height, limits)?;
    sheet.fill_rect(0, 0, width, height, BACKGROUND);
    label_font::draw(&mut sheet, MARGIN, MARGIN, &scene.label, LABEL);
    let image = scene_view(doc, scene, &frame, limits)?;
    copy(
        &mut sheet,
        &image,
        MARGIN,
        MARGIN + label_font::HEIGHT + LABEL_GAP,
    );
    Ok(sheet)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `q v q*` for a unit quaternion `[x, y, z, w]`, as glTF turns a node.
    fn rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
        let cross = |a: [f32; 3], b: [f32; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let u = [q[0], q[1], q[2]];
        let t = cross(u, v).map(|c| 2.0 * c);
        let ut = cross(u, t);
        [0, 1, 2].map(|i| v[i] + q[3] * t[i] + ut[i])
    }

    #[test]
    fn scene_instances_turn_as_gltf_turns_them() {
        // A long box toward +X, so that a turn shows.
        let doc = Document::parse(
            "palette p\n  g #4f8a3a\n  s #8f97a3\n\
             terrain field 6x6 cell=2 palette=p key=g\n  noise cell=3 range=0..1\n\
             model stick palette=p unit=0.5\n  box size=4x1x1 key=s\n\
             scatter s on=field seed=3\n  place stick spacing=2 density=0.3 rotate=random scale=0.5..2\n",
        )
        .unwrap();
        let scatter = doc.scatter("s").unwrap();
        let limits = Limits::default();
        let mut tris = Vec::new();
        assert!(visit_scene(&doc, scatter, &limits, true, &mut |t, _| tris.push(*t)).unwrap());
        let ground = doc.find("field").unwrap();
        let (at, cell) = model::placement(&doc, ground);
        let skip = model::triangles(&doc, ground, u64::MAX)
            .map(|(o, c)| o.len() + c.len())
            .unwrap();
        let stick = doc.find("stick").unwrap();
        let (origin, unit) = model::placement(&doc, stick);
        let (own, _) = model::triangles(&doc, stick, u64::MAX).unwrap();
        let instances = scatter.groups()[0].instances();
        assert!(instances.len() > 1);
        assert!(instances.iter().any(|i| i.rotation[1].abs() > 0.3));
        assert_eq!(tris.len(), skip + own.len() * instances.len());
        for (j, i) in instances.iter().enumerate() {
            for (k, t) in own.iter().enumerate() {
                let got = tris[skip + j * own.len() + k];
                for (q, g) in t.corners.iter().zip(got.corners) {
                    let meters = rotate(
                        i.rotation,
                        [0, 1, 2].map(|a| (q[a] - origin[a]) * unit * i.scale),
                    );
                    for a in 0..3 {
                        let want = at[a] + (i.translation[a] + meters[a]) / cell;
                        assert!((want - g[a]).abs() < 1e-4, "{want} vs {}", g[a]);
                    }
                }
            }
        }
    }
}
