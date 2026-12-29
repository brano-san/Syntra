use crate::WindowsError;
use crate::threading::ThreadBound;
use std::collections::HashMap;
use syntra_gfx::text::{FontFamily, FontMetrics, FontStyle, GlyphBitmap, GlyphKey, ShapedGlyph, ShapedText, TextBackend};

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::slice::from_raw_parts;
use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Graphics::DirectWrite::*;
use windows_core::{implement, ComObject, IUnknown, Ref, BOOL};

#[cfg(test)]
mod tests;

struct Face {
    font: IDWriteFontFace,
    color: bool,
}

impl Face {
    fn new(font: IDWriteFontFace) -> Self {
        // SAFETY: The face remains alive throughout the query, including the optional interface.
        let color = font.cast::<IDWriteFontFace2>().map_or(true, |face| unsafe { face.IsColorFont().as_bool() });
        Self { font, color }
    }
}

#[derive(Default)]
struct Shaping {
    faces: Vec<Face>,
    byte_of: Vec<u32>,
    first_char: Vec<u32>,
    glyphs: Vec<ShapedGlyph>,
    base_y: Option<f32>,
}

#[implement(IDWriteTextRenderer, Agile = false)]
struct Collector(ThreadBound<RefCell<Shaping>>);

impl IDWritePixelSnapping_Impl for Collector_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const c_void) -> windows_core::Result<BOOL> {
        Ok(true.into())
    }
    fn GetCurrentTransform(&self, _: *const c_void, transform: *mut DWRITE_MATRIX) -> windows_core::Result<()> {
        // SAFETY: DirectWrite supplies a writable matrix for this callback.
        unsafe { *transform = DWRITE_MATRIX { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, dx: 0.0, dy: 0.0 } };
        Ok(())
    }
    fn GetPixelsPerDip(&self, _: *const c_void) -> windows_core::Result<f32> {
        Ok(1.0)
    }
}

impl IDWriteTextRenderer_Impl for Collector_Impl {
    fn DrawGlyphRun(&self, _: *const c_void, x: f32, y: f32, _: DWRITE_MEASURING_MODE, run: *const DWRITE_GLYPH_RUN, desc: *const DWRITE_GLYPH_RUN_DESCRIPTION, _: Ref<IUnknown>) -> windows_core::Result<()> {
        // SAFETY: The glyph run arrays and description are borrowed only during DrawGlyphRun.
        let (run, desc, face, ids, advances, offsets, cluster_map) = unsafe {
            let run = &*run;
            let desc = &*desc;
            let Some(face) = run.fontFace.as_ref() else { return Ok(()) };
            let n = run.glyphCount as usize;
            let ids = if n == 0 || run.glyphIndices.is_null() { &[][..] } else { from_raw_parts(run.glyphIndices, n) };
            let advances = if run.glyphAdvances.is_null() { &[][..] } else { from_raw_parts(run.glyphAdvances, n) };
            let offsets = if run.glyphOffsets.is_null() { &[][..] } else { from_raw_parts(run.glyphOffsets, n) };
            let cluster_map = if desc.clusterMap.is_null() { &[][..] } else { from_raw_parts(desc.clusterMap, desc.stringLength as usize) };
            (run, desc, face, ids, advances, offsets, cluster_map)
        };
        let n = run.glyphCount as usize;
        let mut shaping = self.0.get()?.borrow_mut();
        let Shaping { faces, byte_of, first_char, glyphs, base_y } = &mut *shaping;
        let font = match faces.iter().position(|f| f.font.as_raw() == face.as_raw()) {
            Some(i) => i as u16,
            None => {
                if faces.len() >= u16::MAX as usize {
                    return Err(windows::Win32::Foundation::E_OUTOFMEMORY.into());
                }
                faces.push(Face::new(face.clone()));
                (faces.len() - 1) as u16
            }
        };
        let base = *base_y.get_or_insert(y);
        first_char.clear();
        first_char.resize(n, u32::MAX);
        for (j, &g) in cluster_map.iter().enumerate().rev() {
            if let Some(slot) = first_char.get_mut(g as usize) {
                *slot = j as u32;
            }
        }
        glyphs.reserve(n);
        let mut cluster = 0u32;
        let mut pen = 0.0;
        for (i, &first) in first_char.iter().enumerate() {
            if first != u32::MAX {
                cluster = first;
            }
            let adv = advances.get(i).copied().unwrap_or_default();
            let (ox, oy) = offsets.get(i).map_or((0.0, 0.0), |o| (o.advanceOffset, o.ascenderOffset));
            let px = if run.bidiLevel & 1 == 1 { x - pen - adv - ox } else { x + pen + ox };
            let utf16 = (desc.textPosition + cluster) as usize;
            let byte = byte_of.get(utf16).or_else(|| byte_of.last()).copied().unwrap_or(utf16 as u32);
            glyphs.push(ShapedGlyph { font, id: ids.get(i).copied().unwrap_or_default(), x: px, y: y - base - oy, cluster: byte, rtl: run.bidiLevel & 1 == 1, advance: adv });
            pen += adv;
        }
        Ok(())
    }
    fn DrawUnderline(&self, _: *const c_void, _: f32, _: f32, _: *const DWRITE_UNDERLINE, _: Ref<IUnknown>) -> windows_core::Result<()> {
        Ok(())
    }
    fn DrawStrikethrough(&self, _: *const c_void, _: f32, _: f32, _: *const DWRITE_STRIKETHROUGH, _: Ref<IUnknown>) -> windows_core::Result<()> {
        Ok(())
    }
    fn DrawInlineObject(&self, _: *const c_void, _: f32, _: f32, _: Ref<IDWriteInlineObject>, _: BOOL, _: BOOL, _: Ref<IUnknown>) -> windows_core::Result<()> {
        Ok(())
    }
}

pub struct DWriteText {
    factory: IDWriteFactory2,
    collection: IDWriteFontCollection,
    default_ui: PCWSTR,
    ui_family: Vec<u16>,
    reading_family: Vec<u16>,
    icon_family: PCWSTR,
    serif: PCWSTR,
    default_mono: PCWSTR,
    mono_family: Vec<u16>,
    formats: HashMap<FontStyle, IDWriteTextFormat>,
    primary: HashMap<(FontFamily, bool), Option<DWRITE_FONT_METRICS>>,
    collector: ComObject<Collector>,
    renderer: IDWriteTextRenderer,
    wide: Vec<u16>,
}

impl DWriteText {
    pub fn new() -> Result<Self, WindowsError> {
        Self::fonts().map(Self::with_fonts)
    }

    pub(crate) fn fonts() -> Result<(IDWriteFactory2, IDWriteFontCollection), WindowsError> {
        // SAFETY: The factory and collection outputs remain valid through both calls.
        unsafe {
            let factory: IDWriteFactory2 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut collection = None;
            factory.GetSystemFontCollection(&mut collection, false)?;
            let collection = collection.ok_or_else(|| WindowsError::new(windows::Win32::Foundation::E_FAIL, "no system font collection"))?;
            Ok((factory, collection))
        }
    }

    pub(crate) fn with_fonts((factory, collection): (IDWriteFactory2, IDWriteFontCollection)) -> Self {
        // SAFETY: Static family names are terminated and the collection is owned by this backend.
        unsafe {
            let has = |name: PCWSTR| {
                let (mut i, mut exists) = (0u32, BOOL(0));
                collection.FindFamilyName(name, &mut i, &mut exists).is_ok() && exists.as_bool()
            };
            let default_ui = if has(w!("Segoe UI Variable")) {
                w!("Segoe UI Variable")
            } else if has(w!("Segoe UI Variable Text")) {
                w!("Segoe UI Variable Text")
            } else {
                w!("Segoe UI")
            };
            let icon_family = if has(w!("Segoe Fluent Icons")) { w!("Segoe Fluent Icons") } else { w!("Segoe MDL2 Assets") };
            let mono_family = if has(w!("Cascadia Mono")) { w!("Cascadia Mono") } else { w!("Consolas") };
            let serif = if has(w!("Georgia")) { w!("Georgia") } else { w!("Cambria") };
            let collector = ComObject::new(Collector(ThreadBound::new(RefCell::default())));
            let renderer: IDWriteTextRenderer = collector.to_interface();
            Self {
                factory,
                collection,
                default_ui,
                reading_family: default_ui.as_wide().iter().copied().chain([0]).collect(),
                ui_family: default_ui.as_wide().iter().copied().chain([0]).collect(),
                icon_family,
                serif,
                default_mono: mono_family,
                mono_family: mono_family.as_wide().iter().copied().chain([0]).collect(),
                formats: HashMap::default(),
                primary: HashMap::default(),
                collector,
                renderer,
                wide: Vec::new(),
            }
        }
    }

    fn family(&self, f: FontFamily) -> PCWSTR {
        match f {
            FontFamily::Reading => PCWSTR(self.reading_family.as_ptr()),
            FontFamily::Ui => PCWSTR(self.ui_family.as_ptr()),
            FontFamily::Serif => self.serif,
            FontFamily::Icons => self.icon_family,
            FontFamily::Mono => PCWSTR(self.mono_family.as_ptr()),
        }
    }

    fn has_family(&self, name: PCWSTR) -> bool {
        let (mut i, mut exists) = (0u32, BOOL(0));
        // SAFETY: The family name is NUL terminated by the caller.
        unsafe { self.collection.FindFamilyName(name, &mut i, &mut exists).is_ok() && exists.as_bool() }
    }

    fn family_name(family: &IDWriteFontFamily) -> Option<String> {
        // SAFETY: DirectWrite supplies the required length for the writable name buffer.
        unsafe {
            let names = family.GetFamilyNames().ok()?;
            let (mut i, mut exists) = (0u32, BOOL(0));
            let _ = names.FindLocaleName(w!("en-us"), &mut i, &mut exists);
            let i = if exists.as_bool() { i } else { 0 };
            let len = names.GetStringLength(i).ok()? as usize;
            let mut buf = vec![0u16; len + 1];
            names.GetString(i, &mut buf).ok()?;
            Some(String::from_utf16_lossy(&buf[..len]))
        }
    }

    fn weight(bold: bool) -> DWRITE_FONT_WEIGHT {
        if bold {
            DWRITE_FONT_WEIGHT_BOLD
        } else {
            DWRITE_FONT_WEIGHT_NORMAL
        }
    }

    fn format(&mut self, style: FontStyle) -> Option<IDWriteTextFormat> {
        if let Some(f) = self.formats.get(&style) {
            return Some(f.clone());
        }
        // SAFETY: The selected family buffer stays live until CreateTextFormat returns.
        let f = unsafe {
            let f =
                self.factory.CreateTextFormat(self.family(style.family), &self.collection, Self::weight(style.bold), if style.italic { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL }, DWRITE_FONT_STRETCH_NORMAL, style.px().max(1.0), w!("en-us")).ok()?;
            let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            f
        };
        if self.formats.len() >= 256 {
            self.formats.clear();
        }
        self.formats.insert(style, f.clone());
        Some(f)
    }

    fn design_metrics(&mut self, family: FontFamily, bold: bool) -> Option<DWRITE_FONT_METRICS> {
        if let Some(m) = self.primary.get(&(family, bold)) {
            return *m;
        }
        // SAFETY: The collection and family names are owned by this backend.
        let m = unsafe {
            (|| {
                let (mut i, mut exists) = (0u32, BOOL(0));
                self.collection.FindFamilyName(self.family(family), &mut i, &mut exists).ok()?;
                let font = self.collection.GetFontFamily(i).ok()?.GetFirstMatchingFont(Self::weight(bold), DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL).ok()?;
                let mut m = DWRITE_FONT_METRICS::default();
                font.GetMetrics(&mut m);
                Some(m)
            })()
        };
        self.primary.insert((family, bold), m);
        m
    }
}

impl TextBackend for DWriteText {
    fn set_ui_family(&mut self, name: &str) -> bool {
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let found = !name.is_empty() && !name.contains('\0') && self.has_family(PCWSTR(wide.as_ptr()));
        // SAFETY: The default UI name is a static wide string.
        self.ui_family = if found { wide } else { unsafe { self.default_ui.as_wide() }.iter().copied().chain([0]).collect() };
        self.formats.retain(|style, _| style.family != FontFamily::Ui);
        self.primary.retain(|(family, _), _| *family != FontFamily::Ui);
        found || name.is_empty()
    }

    fn set_reading_family(&mut self, name: &str) -> bool {
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let found = !name.is_empty() && !name.contains('\0') && self.has_family(PCWSTR(wide.as_ptr()));
        // SAFETY: The default UI font points to a static wide string.
        self.reading_family = if found { wide } else { unsafe { self.default_ui.as_wide() }.iter().copied().chain([0]).collect() };
        self.formats.retain(|style, _| style.family != FontFamily::Reading);
        self.primary.retain(|(family, _), _| *family != FontFamily::Reading);
        found || name.is_empty()
    }

    fn set_mono_family(&mut self, name: &str) -> bool {
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let found = !name.is_empty() && !name.contains('\0') && self.has_family(PCWSTR(wide.as_ptr()));
        // SAFETY: The default monospace name is a static wide string.
        self.mono_family = if found { wide } else { unsafe { self.default_mono.as_wide() }.iter().copied().chain([0]).collect() };
        self.formats.retain(|style, _| style.family != FontFamily::Mono);
        self.primary.retain(|(family, _), _| *family != FontFamily::Mono);
        found || name.is_empty()
    }

    fn families(&mut self) -> Vec<String> {
        // SAFETY: The collection remains alive during enumeration.
        let n = unsafe { self.collection.GetFontFamilyCount() };
        // SAFETY: Each index is below the collection count.
        let mut out: Vec<String> = (0..n).filter_map(|i| unsafe { self.collection.GetFontFamily(i) }.ok()).filter_map(|f| Self::family_name(&f)).filter(|s| !s.is_empty()).collect();
        out.sort_by_key(|s| s.to_lowercase());
        out.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        out
    }

    fn shape(&mut self, text: &str, style: FontStyle, out: &mut ShapedText) {
        out.glyphs.clear();
        out.width = 0.0;
        if text.is_empty() {
            return;
        }
        let Some(format) = self.format(style) else { return };
        self.wide.clear();
        let Ok(collected) = self.collector.0.get() else { return };
        let mut shaping = collected.borrow_mut();
        shaping.byte_of.clear();
        let ascii = text.is_ascii();
        if ascii {
            self.wide.extend(text.bytes().map(u16::from));
        } else {
            for (b, c) in text.char_indices() {
                let mut buf = [0u16; 2];
                for &u in c.encode_utf16(&mut buf).iter() {
                    self.wide.push(u);
                    shaping.byte_of.push(b as u32);
                }
            }
            shaping.byte_of.push(text.len() as u32);
        }
        // SAFETY: The layout borrows live text and the renderer is held through Draw.
        unsafe {
            let Ok(layout) = self.factory.CreateTextLayout(&self.wide, &format, 1.0e6, 1.0e6) else { return };
            let rtl = !ascii
                && text
                    .chars()
                    .find_map(|c| match unicode_bidi::bidi_class(c) {
                        unicode_bidi::BidiClass::L => Some(false),
                        unicode_bidi::BidiClass::R | unicode_bidi::BidiClass::AL => Some(true),
                        _ => None,
                    })
                    .unwrap_or(false);
            if rtl {
                if layout.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT).is_err() {
                    return;
                }
                let mut metrics = DWRITE_TEXT_METRICS::default();
                if layout.GetMetrics(&mut metrics).is_err() || layout.SetMaxWidth(metrics.widthIncludingTrailingWhitespace.max(1.)).is_err() {
                    return;
                }
            }
            shaping.base_y = None;
            shaping.glyphs = std::mem::take(&mut out.glyphs);
            drop(shaping);
            let drawn = layout.Draw(None, &self.renderer, 0.0, 0.0);
            out.glyphs = std::mem::take(&mut collected.borrow_mut().glyphs);
            if drawn.is_err() {
                out.glyphs.clear();
                return;
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut m).is_ok() {
                out.width = m.widthIncludingTrailingWhitespace;
            }
        }
    }

    fn rasterize(&mut self, key: GlyphKey, out: &mut GlyphBitmap) -> bool {
        let Ok(collected) = self.collector.0.get() else { return false };
        let shaping = collected.borrow();
        let Some(face) = shaping.faces.get(key.font as usize) else { return false };
        let id = key.id;
        let advance = 0.0f32;
        let offset = DWRITE_GLYPH_OFFSET::default();
        let run = DWRITE_GLYPH_RUN { fontFace: ManuallyDrop::new(Some(face.font.clone())), fontEmSize: key.size_q as f32 / 4.0, glyphCount: 1, glyphIndices: &id, glyphAdvances: &advance, glyphOffsets: &offset, isSideways: false.into(), bidiLevel: 0 };
        out.color = false;
        out.lcd = false;
        if face.color && self.color_glyph(&run, key, out).is_some() {
            drop(ManuallyDrop::into_inner(run.fontFace));
            return true;
        }
        // SAFETY: The font face, glyph, offsets and advance live until analysis completes.
        let result = unsafe {
            (|| {
                let analysis = self.factory.CreateGlyphRunAnalysis(&run, None, DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC, DWRITE_MEASURING_MODE_NATURAL, DWRITE_GRID_FIT_MODE_DEFAULT, DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE, key.subpx as f32 / 4.0, 0.0).ok()?;
                let r = analysis.GetAlphaTextureBounds(DWRITE_TEXTURE_ALIASED_1x1).ok()?;
                let (w, h) = ((r.right - r.left).max(0) as u32, (r.bottom - r.top).max(0) as u32);
                if w > 4096 || h > 4096 {
                    return None;
                }
                out.left = r.left;
                out.top = -r.top;
                out.width = w;
                out.height = h;
                out.data.resize(w as usize * h as usize, 0);
                if w > 0 && h > 0 {
                    analysis.CreateAlphaTexture(DWRITE_TEXTURE_ALIASED_1x1, &r, &mut out.data).ok()?;
                }
                Some(())
            })()
        };
        drop(ManuallyDrop::into_inner(run.fontFace));
        result.is_some()
    }

    fn metrics(&mut self, style: FontStyle) -> FontMetrics {
        let px = style.px();
        match self.design_metrics(style.family, style.bold) {
            Some(m) if m.designUnitsPerEm > 0 => {
                let k = px / m.designUnitsPerEm as f32;
                FontMetrics { ascent: m.ascent as f32 * k, descent: m.descent as f32 * k }
            }
            _ => FontMetrics { ascent: px * 0.8, descent: px * 0.2 },
        }
    }
}

impl DWriteText {
    fn color_glyph(&self, run: &DWRITE_GLYPH_RUN, key: GlyphKey, out: &mut GlyphBitmap) -> Option<()> {
        // SAFETY: Each layer is analyzed before advancing its enumerator and masks match the reported bounds.
        unsafe {
            let runs = self.factory.TranslateColorGlyphRun(key.subpx as f32 / 4., 0., run, None, DWRITE_MEASURING_MODE_NATURAL, None, 0).ok()?;
            let mut layers = Vec::new();
            let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
            while runs.MoveNext().ok()?.as_bool() {
                let layer = runs.GetCurrentRun().ok()?.as_ref()?;
                let analysis = self
                    .factory
                    .CreateGlyphRunAnalysis(&layer.glyphRun, None, DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC, DWRITE_MEASURING_MODE_NATURAL, DWRITE_GRID_FIT_MODE_DEFAULT, DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE, layer.baselineOriginX, layer.baselineOriginY)
                    .ok()?;
                let rect = analysis.GetAlphaTextureBounds(DWRITE_TEXTURE_ALIASED_1x1).ok()?;
                if rect.left >= rect.right || rect.top >= rect.bottom {
                    continue;
                }
                l = l.min(rect.left);
                t = t.min(rect.top);
                r = r.max(rect.right);
                b = b.max(rect.bottom);
                layers.push((rect, analysis, layer.runColor));
            }
            if layers.is_empty() || r.checked_sub(l)? > 4096 || b.checked_sub(t)? > 4096 {
                return None;
            }
            let w = (r - l) as usize;
            let h = (b - t) as usize;
            out.data.clear();
            out.data.resize(w * h * 4, 0);
            let mut mask = Vec::new();
            for (rect, analysis, color) in layers {
                let stride = (rect.right - rect.left) as usize;
                mask.resize(stride * (rect.bottom - rect.top) as usize, 0);
                analysis.CreateAlphaTexture(DWRITE_TEXTURE_ALIASED_1x1, &rect, &mut mask).ok()?;
                for (i, &coverage) in mask.iter().enumerate() {
                    let a = color.a * coverage as f32 / 255.;
                    let offset = 4 * ((i / stride + (rect.top - t) as usize) * w + i % stride + (rect.left - l) as usize);
                    for (dst, src) in out.data[offset..offset + 4].iter_mut().zip([color.r, color.g, color.b, 1.]) {
                        *dst = (src * a * 255. + *dst as f32 * (1. - a)).round() as u8;
                    }
                }
            }
            out.left = l;
            out.top = -t;
            out.width = w as u32;
            out.height = h as u32;
            out.color = true;
            Some(())
        }
    }
}
