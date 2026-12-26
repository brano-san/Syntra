use windows::core::{w, Owned};
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::{
    DataExchange::*,
    Memory::*,
    Ole::{CF_DIB, CF_DIBV5, CF_UNICODETEXT},
};
use melro_gfx::shell::ClipboardImage;
use crate::Rgba;
const INFO_HEADER: u32 = 40;
const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;
const LIMIT: usize = 128 << 20;
pub(crate) unsafe fn global_bytes(h: HGLOBAL) -> Option<Vec<u8>> {
    if GlobalSize(h) > LIMIT {
        return None;
    }
    let p = GlobalLock(h) as *const u8;
    if p.is_null() {
        return None;
    }
    let bytes = std::slice::from_raw_parts(p, GlobalSize(h)).to_vec();
    let _ = GlobalUnlock(h);
    Some(bytes)
}

pub(crate) unsafe fn global(bytes: &[u8]) -> Option<Owned<HGLOBAL>> {
    let h = Owned::new(GlobalAlloc(GMEM_MOVEABLE, bytes.len()).ok()?);
    let p = GlobalLock(*h) as *mut u8;
    if p.is_null() {
        return None;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
    let _ = GlobalUnlock(*h);
    Some(h)
}

unsafe fn put(format: u32, bytes: &[u8]) -> bool {
    let Some(h) = global(bytes) else { return false };
    put_global(format, h)
}

pub(crate) unsafe fn put_global(format: u32, h: Owned<HGLOBAL>) -> bool {
    if SetClipboardData(format, Some(HANDLE(h.0))).is_err() {
        return false;
    }
    let _ = Owned::into_raw(h);
    true
}

pub(crate) fn from_dib(b: &[u8]) -> Option<Rgba> {
    let u32_at = |at: usize| b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
    let header = u32_at(0)? as usize;
    let (width, height) = (u32_at(4)? as i32, u32_at(8)? as i32);
    let bits = u16::from_le_bytes([*b.get(14)?, *b.get(15)?]);
    let compression = u32_at(16)?;
    if header < INFO_HEADER as usize || width <= 0 || height == 0 || !matches!(bits, 24 | 32) || !matches!(compression, BI_RGB | BI_BITFIELDS) {
        return None;
    }
    if compression == BI_BITFIELDS && (bits != 32 || [u32_at(40)?, u32_at(44)?, u32_at(48)?] != [0x00FF_0000, 0x0000_FF00, 0x0000_00FF]) {
        return None;
    }
    let masks = if compression == BI_BITFIELDS && header == INFO_HEADER as usize { 12 } else { 0 };
    let (w, h) = (width as usize, height.unsigned_abs() as usize);
    let stride = w.checked_mul(bits as usize / 8)?.div_ceil(4).checked_mul(4)?;
    if w.checked_mul(h)? > LIMIT / 4 {
        return None;
    }
    let pixels = b.get(header.checked_add(masks)?..)?.get(..stride.checked_mul(h)?)?;
    let alpha = bits == 32 && (header >= 108 && u32_at(52)? == 0xff000000 || pixels.chunks_exact(stride).any(|row| row[..w * 4].as_chunks::<4>().0.iter().any(|p| p[3] != 0)));
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let row = if height > 0 { h - 1 - y } else { y };
        for p in pixels[row * stride..][..w * bits as usize / 8].chunks_exact(bits as usize / 8) {
            let a = if alpha { p[3] } else { 255 };
            rgba.extend_from_slice(&[p[2], p[1], p[0], a]);
        }
    }
    Some(Rgba { width: w as u32, height: h as u32, rgba })
}

struct Open;
impl Open {
    fn new(hwnd: HWND) -> Option<Self> {
        // SAFETY: The owner is a live window on this thread.
        unsafe {
            OpenClipboard(Some(hwnd)).ok()?;
        }
        Some(Self)
    }
    fn read(&self, format: u32) -> Option<Vec<u8>> {
        // SAFETY: The clipboard is held open while copying the returned global memory.
        unsafe { global_bytes(HGLOBAL(GetClipboardData(format).ok()?.0)) }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: The guard is created only after successfully opening the clipboard.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

pub fn text(hwnd: HWND) -> Option<String> {
    let bytes = Open::new(hwnd)?.read(CF_UNICODETEXT.0 as u32)?;
    let units = bytes.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).take_while(|&v| v != 0);
    Some(char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect())
}

pub fn set_text(hwnd: HWND, s: &str) -> bool {
    let bytes = s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<_>>();
    let Some(_guard) = Open::new(hwnd) else {
        return false;
    };
    // SAFETY: The guard owns the clipboard and the encoded bytes remain live until copied.
    unsafe { EmptyClipboard().is_ok() && put(CF_UNICODETEXT.0 as u32, &bytes) }
}

fn png_format() -> u32 {
    // SAFETY: The registered name is a static UTF-16 string.
    unsafe { RegisterClipboardFormatW(w!("PNG")) }
}

pub fn image(hwnd: HWND) -> Option<ClipboardImage> {
    let guard = Open::new(hwnd)?;
    let format = png_format();
    if let Some(png) = guard.read(format).filter(|b| b.starts_with(b"\x89PNG\r\n\x1a\n")) {
        return Some(ClipboardImage { png });
    }
    let im = [CF_DIBV5, CF_DIB].into_iter().find_map(|f| from_dib(&guard.read(f.0 as u32)?))?;
    drop(guard);
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, im.width, im.height);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(&im.rgba).ok()?;
    writer.finish().ok()?;
    Some(ClipboardImage { png })
}

fn dib(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let (w, h) = (reader.info().width, reader.info().height);
    let n = w.checked_mul(h)?.checked_mul(4)?;
    if n as usize > LIMIT {
        return None;
    }
    let mut buf = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut buf).ok()?;
    if frame.width != w || frame.height != h {
        return None;
    }
    let mut out = Vec::with_capacity(n as usize + 124);
    for v in [124, w, h, 1 | (32 << 16), 3, n, 3780, 3780, 0, 0, 0xff0000, 0xff00, 0xff, 0xff000000, 0x73524742] {
        out.extend(v.to_le_bytes());
    }
    out.resize(124, 0);
    for row in buf[..frame.buffer_size()].chunks_exact(frame.line_size).rev() {
        for p in row.chunks_exact(frame.color_type.samples()) {
            out.extend(match *p {
                [g] => [g, g, g, 255],
                [g, a] => [g, g, g, a],
                [r, g, b] => [b, g, r, 255],
                [r, g, b, a] => [b, g, r, a],
                _ => return None,
            });
        }
    }
    Some(out)
}

pub fn set_png(hwnd: HWND, png: &[u8]) -> bool {
    let Some(bytes) = dib(png) else {
        return false;
    };
    let Some(_guard) = Open::new(hwnd) else {
        return false;
    };
    let format = png_format();
    // SAFETY: Both byte slices are live and ownership transfers only for successful writes.
    unsafe { format != 0 && EmptyClipboard().is_ok() && put(format, png) && put(CF_DIBV5.0 as u32, &bytes) }
}
#[cfg(test)]
mod tests;
