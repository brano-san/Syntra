use crate::atlas::{Atlas, Slot};
use hashbrown::HashMap;
use std::hash::BuildHasher;
use unicode_segmentation::UnicodeSegmentation;
use crate::render::{Color, DrawList, Rect};
use crate::texture::TexturePool;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum FontFamily {
    Ui,
    Icons,
    Mono,
    Serif,
    Reading,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct FontStyle {
    pub family: FontFamily,
    pub size_q: u16,
    pub bold: bool,
    pub italic: bool,
}

impl FontStyle {
    pub fn new(family: FontFamily, px: f32, bold: bool) -> Self {
        Self { family, size_q: (px * 4.0).round() as u16, bold, italic: false }
    }
    pub fn px(&self) -> f32 {
        self.size_q as f32 / 4.0
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ShapedGlyph {
    pub font: u16,
    pub id: u16,
    pub x: f32,
    pub y: f32,
    pub cluster: u32,
    pub rtl: bool,
    pub advance: f32,
}

#[derive(Clone, Debug, Default)]
pub struct ShapedText {
    pub glyphs: Vec<ShapedGlyph>,
    pub width: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Subpixel {
    #[default]
    None,
    Rgb,
    Bgr,
    Vrgb,
    Vbgr,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct GlyphMode {
    pub subpixel: Subpixel,
    pub hinting: u8,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct GlyphKey {
    pub font: u16,
    pub id: u16,
    pub size_q: u16,
    pub subpx: u8,
    pub subpixel: Subpixel,
}

#[derive(Clone, Debug, Default)]
pub struct GlyphBitmap {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
    pub color: bool,
    pub lcd: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FontMetrics {
    pub ascent: f32,
    pub descent: f32,
}

pub trait TextBackend {
    fn shape(&mut self, text: &str, style: FontStyle, out: &mut ShapedText);
    fn rasterize(&mut self, key: GlyphKey, out: &mut GlyphBitmap) -> bool;
    fn metrics(&mut self, style: FontStyle) -> FontMetrics;
    fn set_ui_family(&mut self, name: &str) -> bool {
        name.is_empty()
    }
    fn families(&mut self) -> Vec<String> {
        Vec::new()
    }
    fn set_reading_family(&mut self, name: &str) -> bool {
        name.is_empty()
    }
    fn set_mono_family(&mut self, name: &str) -> bool {
        name.is_empty()
    }
    fn glyph_mode(&mut self) -> GlyphMode {
        GlyphMode::default()
    }
}

#[derive(Default)]
pub struct Uploads {
    pub rects: Vec<(Slot, usize)>,
    pub masks: Vec<(Slot, usize)>,
    pub data: Vec<u8>,
    compact_masks: bool,
}

impl Uploads {
    pub fn clear(&mut self) {
        self.rects.clear();
        self.masks.clear();
        self.data.clear();
    }
}

#[derive(Clone, Copy)]
struct GlyphSlot {
    uv: [f32; 4],
    bounds: Rect,
    color: bool,
    lcd: bool,
}

struct Cached {
    text: Box<str>,
    style: FontStyle,
    shaped: ShapedText,
}

impl Cached {
    fn bytes(&self) -> usize {
        size_of::<Self>() + 24 + self.text.len() + self.shaped.glyphs.capacity() * size_of::<ShapedGlyph>()
    }
}

#[derive(Default)]
struct Generation {
    map: HashMap<u64, Cached>,
    bytes: usize,
}

struct Shapes {
    hasher: hashbrown::DefaultHashBuilder,
    now: Generation,
    old: Generation,
    oversized: ShapedText,
    budget: usize,
}

impl Shapes {
    fn clear(&mut self) {
        self.now = Generation::default();
        self.old = Generation::default();
        self.oversized = ShapedText::default();
    }
}

pub const MAX_ATLAS_SIZE: u32 = 2048;

const ELLIPSIS: &str = "…";

pub struct Gfx<B: TextBackend> {
    pub text: B,
    pub supports_transparency: bool,
    pub contrast_mode: bool,
    pub system_effects_disabled: bool,
    pub renderer: &'static str,
    pub supports_blur: bool,
    pub supports_regional_blur: bool,
    pub blur_regions: Vec<(Rect, u8)>,
    pub request_blur: bool,
    pub dl: DrawList,
    pub uploads: Uploads,
    atlas: Atlas,
    shapes: Shapes,
    glyphs: HashMap<GlyphKey, Option<GlyphSlot>>,
    metrics: HashMap<FontStyle, FontMetrics>,
    scratch: GlyphBitmap,
    pub atlas_reset: bool,
    atlas_full: bool,
    pub textures: TexturePool,
    ui_family: String,
    ui_found: bool,
    mono_family: String,
    mono_found: bool,
    reading_family: String,
    reading_found: bool,
    font_revision: u32,
    mode: GlyphMode,
}

impl<B: TextBackend> Gfx<B> {
    pub fn with_mask_atlas(text: B, atlas_size: u32) -> Self {
        let mut gfx = Self::new(text, atlas_size);
        gfx.uploads.compact_masks = true;
        gfx
    }

    pub fn new(text: B, atlas_size: u32) -> Self {
        Self {
            text,
            supports_transparency: true,
            contrast_mode: false,
            system_effects_disabled: false,
            renderer: if cfg!(windows) { "Direct3D 11" } else { "OpenGL" },
            supports_blur: false,
            supports_regional_blur: false,
            blur_regions: Vec::new(),
            request_blur: false,
            dl: DrawList::default(),
            uploads: Uploads::default(),
            atlas: Atlas::new(atlas_size),
            shapes: Shapes { hasher: Default::default(), now: Generation::default(), old: Generation::default(), budget: 8 << 20, oversized: ShapedText::default() },
            glyphs: Default::default(),
            metrics: Default::default(),
            scratch: GlyphBitmap::default(),
            atlas_reset: false,
            atlas_full: false,
            textures: TexturePool::default(),
            ui_family: String::new(),
            ui_found: true,
            mono_family: String::new(),
            mono_found: true,
            reading_family: String::new(),
            reading_found: true,
            font_revision: 0,
            mode: GlyphMode::default(),
        }
    }

    pub fn glyph_entries(&self) -> usize {
        self.glyphs.len()
    }

    pub fn glyph_mode(&self) -> GlyphMode {
        self.mode
    }

    pub fn font_revision(&self) -> u32 {
        self.font_revision
    }

    fn fonts_changed(&mut self) {
        self.shapes.clear();
        self.metrics.clear();
        self.font_revision = self.font_revision.wrapping_add(1);
    }

    pub fn set_mono_family(&mut self, name: &str) -> bool {
        if self.mono_family != name {
            self.mono_found = self.text.set_mono_family(name);
            self.mono_family = name.to_owned();
            self.fonts_changed();
        }
        self.mono_found
    }

    pub fn set_reading_family(&mut self, name: &str) -> bool {
        if self.reading_family != name {
            self.reading_found = self.text.set_reading_family(name);
            self.reading_family = name.to_owned();
            self.fonts_changed();
        }
        self.reading_found
    }

    pub fn set_ui_family(&mut self, name: &str) -> bool {
        if self.ui_family != name {
            self.ui_found = self.text.set_ui_family(name);
            self.ui_family = name.to_owned();
            self.fonts_changed();
        }
        self.ui_found
    }

    pub fn begin(&mut self, clear: Color) {
        self.blur_regions.clear();
        self.dl.reset(clear);
        self.shapes.oversized = ShapedText::default();
        self.atlas_reset = false;
        let mode = self.text.glyph_mode();
        if mode != self.mode || self.atlas_full {
            self.mode = mode;
            self.reset_atlas();
        }
        self.textures.begin_frame();
    }

    pub fn cache_bytes(&self) -> usize {
        self.shapes.now.bytes + self.shapes.old.bytes + self.shapes.oversized.glyphs.capacity() * size_of::<ShapedGlyph>()
    }
    pub fn set_cache_budget(&mut self, bytes: usize) {
        self.shapes.budget = bytes;
        if self.cache_bytes() > bytes {
            self.shapes.clear();
        }
    }
    pub fn atlas_size(&self) -> u32 {
        self.atlas.size()
    }
    pub fn atlas_full(&self) -> bool {
        self.atlas_full
    }
    pub fn device_lost(&mut self) -> &[u64] {
        self.reset_atlas();
        self.textures.device_lost()
    }

    pub fn reset_atlas(&mut self) {
        self.split().1.reset();
    }
    pub fn resize_atlas(&mut self, size: u32) {
        self.atlas = Atlas::new(size);
        self.atlas_full = true;
    }

    fn split(&mut self) -> (&mut Shapes, GlyphCtx<'_, B>) {
        let Self { shapes, text, glyphs, atlas, uploads, dl, scratch, atlas_reset, atlas_full, mode, .. } = self;
        (shapes, GlyphCtx { text, glyphs, atlas, uploads, dl, scratch, atlas_reset, atlas_full, subpixel: mode.subpixel })
    }

    pub fn metrics(&mut self, style: FontStyle) -> FontMetrics {
        if self.metrics.len() >= 1024 {
            self.metrics.clear();
        }
        let text = &mut self.text;
        *self.metrics.entry(style).or_insert_with(|| text.metrics(style))
    }

    pub fn shape(&mut self, s: &str, style: FontStyle) -> &ShapedText {
        shape(&mut self.shapes, &mut self.text, s, style)
    }

    pub fn measure(&mut self, s: &str, style: FontStyle) -> f32 {
        let width = self.shape(s, style).width;
        self.shapes.oversized = ShapedText::default();
        width
    }

    pub fn caret_x(&mut self, s: &str, style: FontStyle, idx: usize) -> f32 {
        let cells = cells(s, self.shape(s, style));
        self.shapes.oversized = ShapedText::default();
        caret(&cells, idx)
    }

    pub fn hit(&mut self, s: &str, style: FontStyle, x: f32) -> usize {
        let cells = cells(s, self.shape(s, style));
        self.shapes.oversized = ShapedText::default();
        hit(&cells, x)
    }

    pub fn text(&mut self, x: f32, y: f32, s: &str, style: FontStyle, color: Color, max_w: f32) -> f32 {
        let width = self.draw_text(x, y, s, style, color, max_w);
        self.shapes.oversized = ShapedText::default();
        width
    }
    fn draw_text(&mut self, x: f32, y: f32, s: &str, style: FontStyle, color: Color, max_w: f32) -> f32 {
        let (shapes, mut ctx) = self.split();
        let t = shape(shapes, ctx.text, s, style);
        if t.width <= max_w {
            for g in &t.glyphs {
                ctx.draw(x + g.x, y + g.y, g, style, color);
            }
            return t.width;
        }
        let ell = shape(shapes, ctx.text, ELLIPSIS, style).width;
        if max_w < ell {
            return 0.;
        }
        let t = shape(shapes, ctx.text, s, style);
        let mut end = 0.;
        let mut cut = 0;
        for c in cells(s, t) {
            if end + c.width() > max_w - ell {
                break;
            }
            end += c.width();
            cut = c.end;
        }
        let prefix = shape(shapes, ctx.text, &s[..cut], style);
        for g in &prefix.glyphs {
            ctx.draw(x + g.x, y + g.y, g, style, color);
        }
        let end = prefix.width;
        for g in &shape(shapes, ctx.text, ELLIPSIS, style).glyphs {
            ctx.draw(x + end + g.x, y + g.y, g, style, color);
        }
        end + ell
    }

    pub fn image(&mut self, key: u64, r: Rect) -> bool {
        self.image_alpha(key, r, 255)
    }
    pub fn image_alpha(&mut self, key: u64, r: Rect, alpha: u8) -> bool {
        self.textures.draw(&mut self.dl, key, r, alpha)
    }
}

fn shape<'a, B: TextBackend>(shapes: &'a mut Shapes, text: &mut B, s: &str, style: FontStyle) -> &'a ShapedText {
    let Shapes { now, old, budget, oversized, hasher } = shapes;
    *oversized = ShapedText::default();
    let k = hasher.hash_one((s, style));
    let matches = |c: &Cached| c.style == style && &*c.text == s;
    if now.map.get(&k).is_some_and(matches) {
        return &now.map[&k].shaped;
    }
    if let Some(c) = now.map.remove(&k) {
        now.bytes -= c.bytes();
    }
    let item = if let Some(c) = old.map.remove(&k).inspect(|c| old.bytes -= c.bytes()).filter(matches) {
        c
    } else {
        let mut shaped = ShapedText::default();
        let _shape = crate::diagnostics::span("shape_miss");
        text.shape(s, style, &mut shaped);
        if s.len() + size_of::<Cached>() + 24 + shaped.glyphs.capacity() * size_of::<ShapedGlyph>() > *budget {
            *now = Generation::default();
            *old = Generation::default();
            *oversized = shaped;
            return oversized;
        }
        Cached { text: s.into(), style, shaped }
    };
    let bytes = item.bytes();
    if now.bytes + bytes > *budget / 2 && now.bytes > 0 {
        *old = std::mem::take(now);
    }
    if now.bytes + old.bytes + bytes > *budget {
        *old = Generation::default();
    }
    now.bytes += bytes;
    &now.map.entry(k).or_insert(item).shaped
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Cell {
    pub start: usize,
    pub end: usize,
    pub a: f32,
    pub b: f32,
}
impl Cell {
    pub fn width(self) -> f32 {
        (self.b - self.a).abs()
    }
}
pub(crate) fn simple_character(c: char) -> bool {
    matches!(c, ' '..='~' | 'А'..='я' | 'ё' | 'Ё')
}

fn direct_cells<'a>(s: &str, t: &'a ShapedText) -> Option<impl ExactSizeIterator<Item = Cell> + 'a> {
    if s.len() < t.glyphs.len() || s.len() > t.glyphs.len().saturating_mul(2) {
        return None;
    }
    let mut chars = s.char_indices();
    for glyph in &t.glyphs {
        let (start, c) = chars.next()?;
        let right = glyph.x + glyph.advance;
        if glyph.cluster as usize != start || glyph.rtl || right <= glyph.x || !simple_character(c) {
            return None;
        }
    }
    if chars.next().is_some() {
        return None;
    }
    let len = s.len();
    Some(t.glyphs.iter().enumerate().map(move |(i, glyph)| Cell { start: glyph.cluster as usize, end: t.glyphs.get(i + 1).map_or(len, |next| next.cluster as usize), a: glyph.x, b: glyph.x + glyph.advance }))
}

pub(crate) fn cells(s: &str, t: &ShapedText) -> Vec<Cell> {
    direct_cells(s, t).map_or_else(|| clustered_cells(s, t), Iterator::collect)
}

pub(crate) fn visit_cells(s: &str, t: &ShapedText, visit: impl FnMut(Cell)) {
    if let Some(cells) = direct_cells(s, t) {
        cells.for_each(visit);
    } else {
        clustered_cells(s, t).into_iter().for_each(visit);
    }
}

fn clustered_cells(s: &str, t: &ShapedText) -> Vec<Cell> {
    if s.is_empty() {
        return Vec::new();
    }
    let mut bounds = Vec::with_capacity(t.glyphs.len() + 1);
    bounds.extend(s.grapheme_indices(true).map(|(i, _)| i));
    bounds.push(s.len());
    let mut groups = Vec::<(usize, f32, f32, bool)>::with_capacity(t.glyphs.len() + 1);
    for g in &t.glyphs {
        let i = bounds.partition_point(|&b| b <= g.cluster as usize).saturating_sub(1).min(bounds.len() - 2);
        let right = g.x + g.advance;
        if let Some(p) = groups.last_mut().filter(|p| p.0 == i) {
            p.1 = p.1.min(g.x);
            p.2 = p.2.max(right);
        } else {
            groups.push((i, g.x, right, g.rtl));
        }
    }
    groups.sort_by(|a, b| a.1.total_cmp(&b.1));
    for i in 0..groups.len() {
        if groups[i].2 <= groups[i].1 {
            groups[i].2 = groups.get(i + 1).map_or(t.width, |p| p.1);
        }
    }
    groups.sort_by_key(|g| g.0);
    if groups.first().is_none_or(|g| g.0 != 0) {
        groups.insert(0, (0, 0., groups.first().map_or(t.width, |p| p.1), false));
    }
    groups.push((bounds.len() - 1, t.width, t.width, false));
    let mut result = Vec::with_capacity(bounds.len() - 1);
    for pair in groups.windows(2) {
        let (i, left, right, rtl) = pair[0];
        let n = pair[1].0 - i;
        let (start, end) = if rtl { (right, left) } else { (left, right) };
        let x = |k: usize| start + (end - start) * (k as f32 / n as f32);
        for k in 0..n {
            result.push(Cell { start: bounds[i + k], end: bounds[i + k + 1], a: x(k), b: x(k + 1) });
        }
    }
    result
}

pub(crate) fn caret(cells: &[Cell], idx: usize) -> f32 {
    let i = cells.partition_point(|c| c.end <= idx);
    cells.get(i).map_or_else(|| cells.last().map_or(0., |c| c.b), |c| c.a)
}

pub(crate) fn hit(cells: &[Cell], x: f32) -> usize {
    let mut best = (0, f32::INFINITY);
    for c in cells {
        let (d, i) = ((x - c.a).abs(), (x - c.b).abs());
        if d.min(i) < best.1 {
            best = if d <= i { (c.start, d) } else { (c.end, i) };
        }
    }
    best.0
}

pub fn lcd_allowed(color: Color) -> bool {
    color.0 >> 24 == 0xFF
}

fn uv(s: Slot, size: u32) -> [f32; 4] {
    let n = size as f32;
    [s.x as f32 / n, s.y as f32 / n, (s.x + s.w) as f32 / n, (s.y + s.h) as f32 / n]
}

struct GlyphCtx<'a, B> {
    text: &'a mut B,
    glyphs: &'a mut HashMap<GlyphKey, Option<GlyphSlot>>,
    atlas: &'a mut Atlas,
    uploads: &'a mut Uploads,
    dl: &'a mut DrawList,
    scratch: &'a mut GlyphBitmap,
    atlas_reset: &'a mut bool,
    atlas_full: &'a mut bool,
    subpixel: Subpixel,
}

impl<B: TextBackend> GlyphCtx<'_, B> {
    #[inline]
    fn draw(&mut self, px: f32, py: f32, g: &ShapedGlyph, style: FontStyle, color: Color) {
        let ix = px.floor();
        let subpx = ((px - ix) * 4.0) as u8 & 3;
        let subpixel = if style.family == FontFamily::Icons { Subpixel::None } else { self.subpixel };
        let key = GlyphKey { font: g.font, id: g.id, size_q: style.size_q, subpx, subpixel };
        let gs = match self.glyphs.get(&key) {
            Some(s) => *s,
            None => self.cache_glyph(key),
        };
        if let Some(gs) = gs {
            let r = Rect { x: ix + gs.bounds.x, y: py.round() + gs.bounds.y, ..gs.bounds };
            if gs.color {
                self.dl.image(r, gs.uv, (color.0 >> 24) as u8);
            } else if gs.lcd && lcd_allowed(color) {
                self.dl.lcd_glyph(r, gs.uv, color);
            } else {
                self.dl.glyph(r, gs.uv, color);
            }
        }
    }

    #[cold]
    fn cache_glyph(&mut self, key: GlyphKey) -> Option<GlyphSlot> {
        let slot = self.rasterize(key);
        if self.glyphs.len() < 65536 {
            self.glyphs.insert(key, slot);
        }
        slot
    }

    fn reset(&mut self) {
        self.atlas.clear();
        self.glyphs.clear();
        self.uploads.clear();
        *self.atlas_reset = true;
        *self.atlas_full = false;
    }

    fn rasterize(&mut self, key: GlyphKey) -> Option<GlyphSlot> {
        self.scratch.data.clear();
        self.scratch.color = false;
        self.scratch.lcd = false;
        if !self.text.rasterize(key, self.scratch) || self.scratch.width == 0 || self.scratch.height == 0 {
            return None;
        }
        let (w, h) = (self.scratch.width, self.scratch.height);
        let per_pixel = if self.scratch.color || self.scratch.lcd { 4 } else { 1 };
        if self.scratch.data.len() != (w as usize).checked_mul(h as usize)?.checked_mul(per_pixel)? {
            return None;
        }
        let Some(slot) = self.atlas.alloc(w, h) else {
            if w < self.atlas.size().max(MAX_ATLAS_SIZE) && h < self.atlas.size().max(MAX_ATLAS_SIZE) {
                *self.atlas_full = true;
            }
            return None;
        };
        let bm = &*self.scratch;
        if self.uploads.compact_masks && !bm.color {
            self.uploads.masks.push((slot, self.uploads.data.len()));
            if bm.lcd {
                self.uploads.data.extend(bm.data.as_chunks::<4>().0.iter().map(|pixel| pixel[3]));
            } else {
                self.uploads.data.extend_from_slice(&bm.data);
            }
        } else {
            self.uploads.rects.push((slot, self.uploads.data.len()));
            if bm.color || bm.lcd {
                self.uploads.data.extend_from_slice(&bm.data);
            } else {
                self.uploads.data.extend(bm.data.iter().flat_map(|&a| [a, a, a, a]));
            }
        }
        let bounds = Rect::new(bm.left as f32, -(bm.top as f32), w as f32, h as f32);
        Some(GlyphSlot { uv: uv(slot, self.atlas.size()), bounds, color: bm.color, lcd: bm.lcd && !bm.color })
    }
}
