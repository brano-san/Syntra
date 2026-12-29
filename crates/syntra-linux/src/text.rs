use crate::fonts::{self, FontFile, Pair};
use std::collections::HashMap;
use syntra_gfx::text::{FontFamily, FontMetrics, FontStyle, GlyphBitmap, GlyphKey, ShapedGlyph, ShapedText, TextBackend};
use harfrust::{Buffer, Direction, Script, ShapeOptions, ShapePlan, ShapePlanKey, ShaperFont, Tag};
use skrifa::{DrawMemory, GlyphId, HintOptions, PathSink, RasterTarget, ScalerFont};
use swash::scale::image::{Content, Image};
use swash::scale::outline::Outline;
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::zeno::{Command, Format, Mask, Origin, PathData, Placement, Vector};
use unicode_bidi::{bidi_class, BidiClass, BidiInfo, Level};

const WGHT: [u8; 4] = *b"wght";
const SEMIBOLD: f32 = 600.0;
const EMBOLDEN_PER_PX: f32 = 1.0 / 32.0;
const NONE: u16 = u16::MAX;
const COLOR_TABLES: [&[u8; 4]; 4] = [b"COLR", b"CBDT", b"sbix", b"SVG "];
const COLOR_SOURCES: [Source; 3] = [Source::ColorOutline(0), Source::ColorBitmap(StrikeWith::BestFit), Source::Outline];
const MAX_HINTERS: usize = 8;

fn premultiplied(p: &[u8; 4]) -> [u8; 4] {
    let a = u32::from(p[3]);
    let m = |c: u8| ((u32::from(c) * a + 127) / 255) as u8;
    [m(p[0]), m(p[1]), m(p[2]), p[3]]
}

fn light_hinting() -> HintOptions {
    HintOptions::auto_fallback().with_target(RasterTarget::Light).with_preserve_linear_metrics(true)
}

struct PathPen<'a>(&'a mut Vec<Command>);

impl PathSink for PathPen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.push(Command::MoveTo(Vector::new(x, y)));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.push(Command::LineTo(Vector::new(x, y)));
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.0.push(Command::QuadTo(Vector::new(cx0, cy0), Vector::new(x, y)));
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.0.push(Command::CurveTo(Vector::new(cx0, cy0), Vector::new(cx1, cy1), Vector::new(x, y)));
    }
    fn close(&mut self) {
        self.0.push(Command::Close);
    }
}

fn alpha_mask(path: &[Command], offset: Vector) -> (Vec<u8>, Placement) {
    let mut mask = Mask::new(path);
    mask.origin(Origin::BottomLeft).offset(offset).render_offset(offset).inspect(|_, _, _| {});
    mask.render()
}

struct Face {
    sw: swash::FontRef<'static>,
    charmap: swash::Charmap<'static>,
    hr: harfrust::Font,
    upem: f32,
    ascent: f32,
    descent: f32,
    vars: Vec<(u32, f32)>,
    embolden: bool,
    italic: bool,
    color: bool,
    ascii: u128,
    plans: Vec<ShapePlan>,
}

impl Face {
    fn open(data: &'static [u8], index: u32, bold: bool, italic: bool) -> Option<Self> {
        let (face_index, instance) = (index & 0xFFFF, index >> 16);
        let sw = swash::FontRef::from_index(data, face_index as usize)?;
        let base = harfrust::Font::new(data, face_index)?;
        let mut vars: Vec<(u32, f32)> = match instance.checked_sub(1).and_then(|i| base.named_instances().get(i)) {
            Some(named) => named.variations().map(|v| (u32::from_be_bytes(v.tag.to_be_bytes()), v.value)).collect(),
            None => Vec::new(),
        };
        let wght = u32::from_be_bytes(WGHT);
        let mut embolden = false;
        if bold {
            if base.axes().get_by_tag(Tag::new(&WGHT)).is_some() {
                vars.retain(|v| v.0 != wght);
                vars.push((wght, SEMIBOLD));
            } else {
                embolden = true;
            }
        }
        let hr = if vars.is_empty() { base } else { base.instance_builder().variations(vars.iter().map(|&(t, v)| (Tag::new(&t.to_be_bytes()), v))).build() };
        let m = sw.metrics(&[]);
        let charmap = sw.charmap();
        let ascii = (0x20u32..0x7F).filter(|&c| charmap.map(c) != 0).fold(0u128, |a, c| a | 1 << c);
        let color = COLOR_TABLES.iter().any(|t| swash::TableProvider::table_by_tag(&sw, swash::tag_from_bytes(t)).is_some());
        Some(Self { sw, charmap, hr, upem: m.units_per_em.max(1) as f32, ascent: m.ascent, descent: m.descent, vars, embolden, italic, color, ascii, plans: Vec::new() })
    }

    fn covers(&self, c: char) -> bool {
        let u = c as u32;
        if u < 128 {
            self.ascii & 1 << u != 0
        } else {
            self.charmap.map(u) != 0
        }
    }

    fn plan(&mut self, direction: Direction, script: Option<Script>) -> usize {
        if let Some(i) = self.plans.iter().position(|p| ShapePlanKey::new(&self.hr, script, direction).matches(p)) {
            return i;
        }
        if self.plans.len() >= 32 {
            self.plans.clear();
        }
        self.plans.push(ShapePlan::new(&self.hr, direction, script, None, &[]));
        self.plans.len() - 1
    }
}

struct Run {
    start: usize,
    end: usize,
    face: u16,
    level: Level,
    script: Option<Script>,
    x: f32,
    width: f32,
    first: usize,
}

#[derive(Clone, Copy)]
struct Placed {
    id: u16,
    cluster: u32,
    advance: f32,
    dx: f32,
    dy: f32,
}

pub struct LinuxText {
    faces: Vec<Face>,
    loaded: HashMap<(usize, u32, bool, bool), u16>,

    fc: fonts::Fontconfig,
    ui: [u16; 4],
    reading: [u16; 4],
    mono: [u16; 4],
    serif: [u16; 4],
    default_ui: [u16; 4],
    default_mono: [u16; 4],
    icons: u16,
    fallback: Vec<FontFile>,
    fallback_faces: HashMap<(usize, bool, bool), u16>,
    chars: HashMap<(char, bool, bool), u16>,
    scale: ScaleContext,
    image: Image,
    outline: Outline,
    path: Vec<Command>,
    hinters: Vec<(u16, u16, ScalerFont)>,
    buffer: Option<Buffer>,
    runs: Vec<Run>,
    placed: Vec<Placed>,
}

impl LinuxText {
    pub fn new() -> Result<Self, crate::LinuxError> {
        let fc = fonts::Fontconfig::load().ok_or(crate::LinuxError::NoFonts)?;
        let mut t = Self {
            faces: Vec::new(),
            loaded: HashMap::default(),

            ui: [0; 4],
            reading: [0; 4],
            mono: [0; 4],
            serif: [0; 4],
            default_ui: [0; 4],
            default_mono: [0; 4],
            fc,
            icons: 0,
            fallback: Vec::new(),
            fallback_faces: HashMap::default(),
            chars: HashMap::default(),
            scale: ScaleContext::new(),
            image: Image::new(),
            outline: Outline::new(),
            path: Vec::new(),
            hinters: Vec::new(),
            buffer: Some(Buffer::new()),
            runs: Vec::new(),
            placed: Vec::new(),
        };

        t.icons = t.load(fonts::ICONS, 0, false, false).ok_or(crate::LinuxError::NoFonts)?;
        t.ui = t.resolve("sans-serif", false).ok_or(crate::LinuxError::NoFonts)?;
        t.mono = t.resolve("monospace", false).unwrap_or(t.ui);
        t.serif = t.resolve("serif", false).unwrap_or(t.ui);
        t.default_ui = t.ui;
        t.reading = t.ui;
        t.default_mono = t.mono;
        t.fallback = t.fc.fallback();
        Ok(t)
    }
    fn resolve(&mut self, name: &str, exact: bool) -> Option<[u16; 4]> {
        let p = self.fc.family(name, exact)?;
        self.load_pair(&p)
    }
    fn load(&mut self, data: &'static [u8], index: u32, bold: bool, italic: bool) -> Option<u16> {
        let key = (data.as_ptr() as usize, index, bold, italic);
        if let Some(&f) = self.loaded.get(&key) {
            return (f != NONE).then_some(f);
        }
        let face = Face::open(data, index, bold, italic).filter(|_| self.faces.len() < NONE as usize);
        let id = match face {
            Some(face) => {
                self.faces.push(face);
                (self.faces.len() - 1) as u16
            }
            None => NONE,
        };
        self.loaded.insert(key, id);
        (id != NONE).then_some(id)
    }

    fn load_file(&mut self, f: &FontFile, bold: bool, italic: bool) -> Option<u16> {
        self.load(fonts::map_file(&f.path)?, f.index, bold, italic)
    }

    fn load_pair(&mut self, p: &Pair) -> Option<[u16; 4]> {
        let mut ids = [0; 4];
        for i in 0..4 {
            let bold = i % 2 == 1 && (p[i] == p[i - 1] || p[i] == p[0]);
            let italic = i >= 2 && (p[i] == p[0] || p[i] == p[1]);
            ids[i] = self.load_file(&p[i], bold, italic)?;
        }
        Some(ids)
    }
    fn primary(&self, style: FontStyle) -> u16 {
        let b = style.bold as usize + 2 * style.italic as usize;
        match style.family {
            FontFamily::Ui => self.ui[b],
            FontFamily::Reading => self.reading[b],
            FontFamily::Serif => self.serif[b],
            FontFamily::Mono => self.mono[b],
            FontFamily::Icons => self.icons,
        }
    }

    fn fallback_face(&mut self, i: usize, bold: bool, italic: bool) -> u16 {
        if let Some(&f) = self.fallback_faces.get(&(i, bold, italic)) {
            return f;
        }
        let file = self.fallback[i].clone();
        let f = self.load_file(&file, bold, italic).unwrap_or(NONE);
        self.fallback_faces.insert((i, bold, italic), f);
        f
    }

    fn face_for(&mut self, primary: u16, c: char, bold: bool, italic: bool) -> u16 {
        if !(0x1f000..=0x1faff).contains(&(c as u32)) && self.faces[primary as usize].covers(c) {
            return primary;
        }
        if let Some(&f) = self.chars.get(&(c, bold, italic)) {
            return if f == NONE { primary } else { f };
        }
        let mut found = NONE;
        for i in 0..self.fallback.len() {
            let f = self.fallback_face(i, false, false);
            if f != NONE && self.faces[f as usize].covers(c) {
                found = if bold || italic { self.fallback_face(i, bold, italic) } else { f };
                break;
            }
        }
        if self.chars.len() >= 16384 {
            self.chars.clear();
        }
        self.chars.insert((c, bold, italic), found);
        if found == NONE {
            primary
        } else {
            found
        }
    }

    fn itemize(&mut self, text: &str, primary: u16, bold: bool, italic: bool) {
        self.runs.clear();
        let run = |start, end, face, level, script| Run { start, end, face, level, script, x: 0.0, width: 0.0, first: 0 };
        let face = &self.faces[primary as usize];
        if text.bytes().all(|b| b < 128 && face.ascii & 1 << b != 0) {
            self.runs.push(run(0, text.len(), primary, Level::ltr(), None));
            return;
        }
        let rtl = text.chars().any(|c| c >= '\u{590}' && matches!(bidi_class(c), BidiClass::R | BidiClass::AL | BidiClass::RLE | BidiClass::RLO | BidiClass::RLI));
        let levels = rtl.then(|| BidiInfo::new(text, Some(Level::ltr())).levels);
        let mut prev: Option<u16> = None;
        for (i, c) in text.char_indices() {
            let level = levels.as_ref().map_or(Level::ltr(), |l| l[i]);
            let joins = |p: u16, faces: &[Face]| matches!(bidi_class(c), BidiClass::BN) || ('\u{FE00}'..='\u{FE0F}').contains(&c) || (matches!(bidi_class(c), BidiClass::NSM) && faces[p as usize].covers(c));
            let face = match prev {
                Some(p) if joins(p, &self.faces) => p,
                _ => self.face_for(primary, c, bold, italic),
            };
            let script = match harfrust::unicode::script(c as u32) {
                Script::COMMON | Script::INHERITED | Script::UNKNOWN => None,
                s => Some(s),
            };
            let end = i + c.len_utf8();
            match self.runs.last_mut() {
                Some(r) if r.face == face && r.level == level && (script.is_none() || r.script.is_none() || r.script == script) => {
                    r.end = end;
                    r.script = r.script.or(script);
                }
                _ => self.runs.push(run(i, end, face, level, script)),
            }
            prev = Some(face);
        }
    }

    fn shape_runs(&mut self, text: &str, px: f32) {
        self.placed.clear();
        let mut buffer = self.buffer.take().unwrap_or_default();
        for run in &mut self.runs {
            let face = &mut self.faces[run.face as usize];
            let direction = if run.level.is_rtl() { Direction::RightToLeft } else { Direction::LeftToRight };
            buffer.clear();
            buffer.push_str(&text[run.start..run.end]);
            buffer.set_direction(direction);
            match run.script {
                Some(s) => buffer.set_script(Some(s)),
                None => buffer.guess_segment_properties(),
            }
            let plan = face.plan(direction, buffer.script());
            let k = px / face.upem;
            run.first = self.placed.len();
            if harfrust::shape(&ShaperFont::new(&face.hr), &mut buffer, ShapeOptions::new().plan(Some(&face.plans[plan]))).is_err() {
                continue;
            }
            for (info, pos) in buffer.glyph_infos().iter().zip(buffer.glyph_positions()) {
                let advance = pos.x_advance as f32 * k;
                run.width += advance;
                self.placed.push(Placed { id: u16::try_from(info.glyph_id).unwrap_or(0), cluster: run.start as u32 + info.cluster, advance, dx: pos.x_offset as f32 * k, dy: -pos.y_offset as f32 * k });
            }
        }
        buffer.clear();
        self.buffer = Some(buffer);
    }

    fn light_path(&mut self, key: GlyphKey, px: f32) -> bool {
        let size_q = key.size_q;
        let at = match self.hinters.iter().position(|h| h.0 == key.font && h.1 == size_q) {
            Some(i) => i,
            None => {
                let font = self.faces[key.font as usize].hr.clone();
                let scaler = if self.hinters.len() >= MAX_HINTERS {
                    let (_, _, mut oldest) = self.hinters.remove(0);
                    oldest.reconfigure(font, px, light_hinting());
                    oldest
                } else {
                    ScalerFont::hinted(font, px, light_hinting())
                };
                self.hinters.push((key.font, size_q, scaler));
                self.hinters.len() - 1
            }
        };
        let scaler = &self.hinters[at].2;
        if scaler.hinting_error().is_some() {
            return false;
        }
        let Some(outline) = scaler.outline(GlyphId::new(u32::from(key.id))) else { return false };
        self.path.clear();
        outline.draw(DrawMemory::Scratch, &mut PathPen(&mut self.path)).is_ok()
    }

    fn swash_path(&mut self, key: GlyphKey, px: f32, hinted: bool) -> bool {
        let face = &self.faces[key.font as usize];
        let mut scaler = self.scale.builder(face.sw).size(px).hint(false).variations(face.vars.iter().copied()).build();
        self.outline.clear();
        if !scaler.scale_outline_into(key.id, &mut self.outline) {
            return false;
        }
        if hinted && self.outline.path().commands().map(|c| std::mem::discriminant(&c)).eq(self.path.iter().map(std::mem::discriminant)) {
            let mut points = self.outline.points_mut().iter_mut();
            let mut copy = |coords: &[Vector]| {
                for (coord, point) in coords.iter().zip(points.by_ref()) {
                    *point = *coord;
                }
            };
            for &command in &self.path {
                match command {
                    Command::MoveTo(p) | Command::LineTo(p) => copy(&[p]),
                    Command::QuadTo(c, p) => copy(&[c, p]),
                    Command::CurveTo(c, d, p) => copy(&[c, d, p]),
                    Command::Close => {}
                }
            }
        }
        if face.embolden {
            self.outline.embolden(px * EMBOLDEN_PER_PX, px * EMBOLDEN_PER_PX);
        }
        self.path.clear();
        if face.italic {
            for p in self.outline.points_mut() {
                p.x += 0.21 * p.y;
            }
        }
        self.path.extend(self.outline.path().commands());
        true
    }

    fn place(&mut self, out: &mut ShapedText) {
        let mut x = 0.0;
        if self.runs.iter().any(|r| r.level.is_rtl()) {
            let levels: Vec<Level> = self.runs.iter().map(|r| r.level).collect();
            for i in BidiInfo::reorder_visual(&levels) {
                self.runs[i].x = x;
                x += self.runs[i].width;
            }
        } else {
            for r in &mut self.runs {
                r.x = x;
                x += r.width;
            }
        }
        out.width = x;
        for (k, r) in self.runs.iter().enumerate() {
            let end = self.runs.get(k + 1).map_or(self.placed.len(), |n| n.first);
            let glyphs = &self.placed[r.first..end];
            let start = out.glyphs.len();
            let mut pen = r.x;
            for g in glyphs {
                out.glyphs.push(ShapedGlyph { font: r.face, id: g.id, x: pen + g.dx, y: g.dy, cluster: g.cluster, rtl: r.level.is_rtl(), advance: g.advance });
                pen += g.advance;
            }
            if r.level.is_rtl() {
                out.glyphs[start..].reverse();
            }
        }
    }
}

impl TextBackend for LinuxText {
    fn shape(&mut self, text: &str, style: FontStyle, out: &mut ShapedText) {
        out.glyphs.clear();
        out.width = 0.0;
        if text.is_empty() {
            return;
        }

        let primary = self.primary(style);
        self.itemize(text, primary, style.bold && style.family != FontFamily::Icons, style.italic);
        self.shape_runs(text, style.px().max(1.0));
        self.place(out);
    }

    fn rasterize(&mut self, key: GlyphKey, out: &mut GlyphBitmap) -> bool {
        let Some(face) = self.faces.get(key.font as usize) else { return false };
        let px = key.size_q as f32 / 4.0;

        if px > 1024.0 || px == 0.0 {
            return false;
        }
        if !face.color {
            let (bold, italic) = (face.embolden, face.italic);
            let hinted = self.light_path(key, px);
            if (!hinted || bold || italic) && !self.swash_path(key, px, hinted) {
                return false;
            }
            let (data, p) = alpha_mask(&self.path, Vector::new(key.subpx as f32 / 4.0, 0.0));
            (out.left, out.top, out.width, out.height, out.data) = (p.left, p.top, p.width, p.height, data);
            out.color = false;
            out.lcd = false;
            return true;
        }
        let mut scaler = self.scale.builder(face.sw).size(px).hint(false).variations(face.vars.iter().copied()).build();
        let mut render = Render::new(&COLOR_SOURCES);
        render.format(Format::Alpha).offset(Vector::new(key.subpx as f32 / 4.0, 0.0));
        if face.embolden {
            render.embolden(px * EMBOLDEN_PER_PX);
        }
        self.image.data.clear();
        if !render.render_into(&mut scaler, key.id, &mut self.image) {
            return false;
        }
        let p = self.image.placement;
        out.left = p.left;
        out.top = p.top;
        out.width = p.width;
        out.height = p.height;
        out.color = self.image.content == Content::Color;
        out.lcd = false;
        out.data.clear();
        let bytes = (p.width * p.height) as usize * if out.color { 4 } else { 1 };
        let Some(pixels) = self.image.data.get(..bytes) else { return false };
        if out.color {
            out.data.extend(pixels.as_chunks::<4>().0.iter().flat_map(premultiplied));
        } else {
            out.data.extend_from_slice(pixels);
        }
        true
    }

    fn metrics(&mut self, style: FontStyle) -> FontMetrics {
        let face = &self.faces[self.primary(style) as usize];
        let k = style.px() / face.upem;
        FontMetrics { ascent: face.ascent * k, descent: face.descent * k }
    }

    fn set_ui_family(&mut self, name: &str) -> bool {
        if name.is_empty() {
            self.ui = self.default_ui;
            return true;
        }
        let Some(p) = self.resolve(name, true) else {
            self.ui = self.default_ui;
            return false;
        };
        self.ui = p;
        true
    }
    fn set_reading_family(&mut self, name: &str) -> bool {
        let chosen = (!name.is_empty()).then(|| self.resolve(name, true)).flatten();
        self.reading = chosen.unwrap_or(self.default_ui);
        name.is_empty() || chosen.is_some()
    }
    fn set_mono_family(&mut self, name: &str) -> bool {
        if name.is_empty() {
            self.mono = self.default_mono;
            return true;
        }
        let Some(p) = self.resolve(name, true) else {
            self.mono = self.default_mono;
            return false;
        };
        self.mono = p;
        true
    }
    fn families(&mut self) -> Vec<String> {
        self.fc.families()
    }
}
