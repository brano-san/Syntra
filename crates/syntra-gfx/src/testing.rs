use crate::text::*;
use crate::render::{Color, DrawList, Instance, kind};
use crate::texture::TextureId;
use hashbrown::HashMap;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
pub struct TestText;
impl TextBackend for TestText {
    fn shape(&mut self, s: &str, style: FontStyle, out: &mut ShapedText) {
        out.glyphs.clear();
        out.width = 0.;
        let info = unicode_bidi::BidiInfo::new(s, None);
        let advance = style.px() * 0.6;
        for p in &info.paragraphs {
            let (levels, runs) = info.visual_runs(p, p.range.clone());
            for run in runs {
                let rtl = levels[run.start].is_rtl();
                let start = out.glyphs.len();
                for (offset, g) in s[run.clone()].grapheme_indices(true) {
                    out.glyphs.push(ShapedGlyph { font: 0, id: u16::from(!g.trim().is_empty()), x: 0., y: 0., advance, cluster: (run.start + offset) as u32, rtl });
                }
                if rtl {
                    out.glyphs[start..].reverse();
                }
                for glyph in &mut out.glyphs[start..] {
                    glyph.x = out.width;
                    out.width += advance;
                }
            }
        }
    }

    fn rasterize(&mut self, key: GlyphKey, out: &mut GlyphBitmap) -> bool {
        if key.id == 0 {
            return false;
        }
        let h = (key.size_q as u32 / 4).max(1);
        let w = (h / 2).max(1);
        out.width = w;
        out.height = h;
        out.left = 0;
        out.top = (h * 4 / 5) as i32;
        out.color = false;
        out.lcd = false;
        out.data.clear();
        out.data.resize((w * h) as usize, 255);
        true
    }

    fn metrics(&mut self, s: FontStyle) -> FontMetrics {
        FontMetrics { ascent: s.px() * 0.8, descent: s.px() * 0.2 }
    }
}

struct Image {
    w: u32,
    h: u32,
    data: Vec<u8>,
}
impl Image {
    fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        let x = (u * self.w as f32) as u32;
        let y = (v * self.h as f32) as u32;
        let i = ((y.min(self.h - 1) * self.w + x.min(self.w - 1)) * 4) as usize;
        std::array::from_fn(|k| self.data[i + k] as f32 / 255.)
    }
}

pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    textures: HashMap<TextureId, Image>,
    atlas: Option<Image>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        Self { width, height, rgba: vec![0; width as usize * height as usize * 4], textures: HashMap::new(), atlas: None }
    }

    pub fn render<B: TextBackend>(&mut self, gfx: &mut Gfx<B>) {
        let size = gfx.atlas_size();
        if self.atlas.as_ref().is_some_and(|im| im.w != size) {
            self.atlas = None;
        }
        if !gfx.uploads.rects.is_empty() || !gfx.uploads.masks.is_empty() {
            let atlas = self.atlas.get_or_insert_with(|| Image { w: size, h: size, data: vec![0; size as usize * size as usize * 4] });
            for &(s, offset) in &gfx.uploads.masks {
                for j in 0..s.h {
                    let start = (((s.y + j) * size + s.x) * 4) as usize;
                    let width = s.w as usize;
                    let src = offset + j as usize * width;
                    let pixels = &mut atlas.data[start..start + width * 4];
                    for (dst, &mask) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(&gfx.uploads.data[src..src + width]) {
                        dst.fill(mask);
                    }
                }
            }
            for &(s, offset) in &gfx.uploads.rects {
                for j in 0..s.h {
                    let i = (((s.y + j) * size + s.x) * 4) as usize;
                    let len = s.w as usize * 4;
                    let src = offset + j as usize * len;
                    atlas.data[i..i + len].copy_from_slice(&gfx.uploads.data[src..src + len]);
                }
            }
            gfx.uploads.clear();
        }
        for id in gfx.textures.evictions() {
            self.textures.remove(&id);
        }
        let Ok(()) = gfx.textures.upload::<std::convert::Infallible>(|u| {
            self.textures.insert(u.id, Image { w: u.w, h: u.h, data: u.rgba.clone() });
            Ok(())
        });
        self.draw(&gfx.dl);
    }

    pub fn draw(&mut self, dl: &DrawList) {
        for p in self.rgba.as_chunks_mut::<4>().0 {
            p.copy_from_slice(&dl.clear.0.to_le_bytes());
        }
        for i in &dl.instances {
            self.paint(i);
        }
    }

    fn paint(&mut self, i: &Instance) {
        let [x, y, w, h] = i.rect;
        let [l, t, r, b] = i.clip;
        let image = match i.texture_id() {
            Some(id) => self.textures.get(&id),
            None => self.atlas.as_ref(),
        };
        for row in y.max(t).floor() as u32..((y + h).min(b).ceil() as u32).min(self.height) {
            for col in x.max(l).floor() as u32..((x + w).min(r).ceil() as u32).min(self.width) {
                let (px, py) = (col as f32 + 0.5, row as f32 + 0.5);
                if px < l || px >= r || py < t || py >= b || px < x || px >= x + w || py < y || py >= y + h {
                    continue;
                }
                let (dx, dy) = (px - x, py - y);
                let mut src = Color(i.color).to_f32();
                match i.kind {
                    kind::BAND => {
                        let [a, b, c, d] = i.uv;
                        let top = a + (c - a) * dx / w;
                        let bottom = b + (d - b) * dx / w;
                        let ratio = ((dy - top) / (bottom - top).max(0.001)).clamp(0., 1.);
                        src[3] *= ((dy - top).min(bottom - dy) + 0.5).clamp(0., 1.) * (i.radius + (i.border - i.radius) * ratio);
                    }
                    kind::SEGMENT => {
                        let [a, b, c, d] = i.uv;
                        let (u, v) = (c - a, d - b);
                        let q = (((dx - a) * u + (dy - b) * v) / (u * u + v * v).max(0.000001)).clamp(0., 1.);
                        src[3] *= (i.radius + 0.5 - (dx - a - u * q).hypot(dy - b - v * q)).clamp(0., 1.);
                    }
                    kind::SOLID | kind::SHADOW => {
                        let blur = if i.kind == kind::SHADOW { i.border } else { 0. };
                        let radius = i.radius.min(w.min(h) * 0.5 - blur);
                        let qx = (dx - w * 0.5).abs() - w * 0.5 + blur + radius;
                        let qy = (dy - h * 0.5).abs() - h * 0.5 + blur + radius;
                        let d = qx.max(0.).hypot(qy.max(0.)) + qx.max(qy).min(0.) - radius;
                        src[3] *= if blur > 0. {
                            let a = (0.5 - d / (2. * blur)).clamp(0., 1.);
                            (a * a * (3. - 2. * a)).powi(2)
                        } else {
                            (0.5 - d).clamp(0., 1.) * if i.border > 0. { (0.5 + d + i.border).clamp(0., 1.) } else { 1. }
                        };
                    }
                    _ => {
                        let Some(image) = image else { continue };
                        let [u, v, s, t] = i.uv;
                        let sample = image.sample(u + (s - u) * dx / w, v + (t - v) * dy / h);
                        if matches!(i.kind, kind::TEXTURE | kind::IMAGE) {
                            for k in 0..3 {
                                src[k] = if i.kind == kind::IMAGE && sample[3] > 0. { sample[k] / sample[3] } else { sample[k] };
                            }
                        }
                        src[3] *= sample[3];
                    }
                }
                let index = ((row * self.width + col) * 4) as usize;
                let dst = &mut self.rgba[index..index + 4];
                let remain = dst[3] as f32 / 255. * (1. - src[3]);
                let alpha = src[3] + remain;
                if alpha > 0. {
                    for k in 0..3 {
                        dst[k] = ((src[k] * src[3] * 255. + dst[k] as f32 * remain) / alpha).round() as u8;
                    }
                    dst[3] = (alpha * 255.).round() as u8;
                }
            }
        }
    }
    #[cfg(feature = "testing")]
    pub fn save_png(&self, path: impl AsRef<std::path::Path>) -> Result<(), png::EncodingError> {
        let mut e = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path)?), self.width, self.height);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let mut writer = e.write_header()?;
        writer.write_image_data(&self.rgba)?;
        writer.finish()
    }
}
