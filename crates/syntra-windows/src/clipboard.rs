use windows::core::{w, Owned};
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::{
    DataExchange::*,
    Memory::*,
    Ole::{CF_HDROP, CF_DIB, CF_DIBV5, CF_UNICODETEXT},
};
use syntra_gfx::input::ClipboardContent;
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};
use crate::Rgba;
const INFO_HEADER: u32 = 40;
const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;
const TEXT_LIMIT: usize = 64 << 20;
const PIXEL_LIMIT: usize = 64 << 20;
const IMAGE_LIMIT: usize = PIXEL_LIMIT * 4 + (1 << 20);
const CHUNK: usize = 1 << 20;

unsafe fn global(bytes: &[u8]) -> Option<Owned<HGLOBAL>> {
    let h = Owned::new(GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len()).ok()?);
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

unsafe fn put_global(format: u32, h: Owned<HGLOBAL>) -> bool {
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
    if w.checked_mul(h)? > PIXEL_LIMIT {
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

struct Access {
    busy: bool,
    writers: usize,
}

static ACCESS: Mutex<Access> = Mutex::new(Access { busy: false, writers: 0 });
static AVAILABLE: Condvar = Condvar::new();

struct Claim;

impl Claim {
    fn acquire(write: bool) -> Option<Self> {
        let mut access = ACCESS.lock().ok()?;
        if write && access.busy {
            access.writers += 1;
            (access, _) = AVAILABLE.wait_timeout_while(access, Duration::from_millis(16), |a| a.busy).ok()?;
            access.writers -= 1;
        }
        if access.busy || !write && access.writers != 0 {
            return None;
        }
        access.busy = true;
        Some(Self)
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if let Ok(mut access) = ACCESS.lock() {
            access.busy = false;
            AVAILABLE.notify_one();
        }
    }
}

struct Open(Claim);
impl Open {
    fn read(hwnd: HWND) -> Option<Self> {
        retry_open(|| Self::new(hwnd, Claim::acquire(false)?))
    }

    fn write(hwnd: HWND) -> Option<Self> {
        Self::new(hwnd, Claim::acquire(true)?)
    }

    fn new(hwnd: HWND, claim: Claim) -> Option<Self> {
        // SAFETY: The owner is a live window on this thread.
        unsafe {
            OpenClipboard(Some(hwnd)).ok()?;
        }
        Some(Self(claim))
    }
    fn dib_format(&self) -> u32 {
        let mut format = 0;
        for _ in 0..256 {
            // SAFETY: The guard holds the clipboard open throughout enumeration.
            format = unsafe { EnumClipboardFormats(format) };
            if format == 0 {
                break;
            }
            if format == CF_DIB.0 as u32 || format == CF_DIBV5.0 as u32 {
                return format;
            }
        }
        CF_DIB.0 as u32
    }

    fn copy(&self, format: u32, bytes: &mut Vec<u8>, limit: usize) -> Option<bool> {
        // SAFETY: The requested formats all use HGLOBAL, owned by the clipboard while open.
        unsafe { copy_chunk(HGLOBAL(GetClipboardData(format).ok()?.0), bytes, limit) }
    }
}

unsafe fn copy_chunk(h: HGLOBAL, bytes: &mut Vec<u8>, limit: usize) -> Option<bool> {
    let len = GlobalSize(h);
    if len == 0 || len > limit || bytes.len() > len {
        return None;
    }
    bytes.try_reserve_exact(len - bytes.len()).ok()?;
    let p = GlobalLock(h) as *const u8;
    if p.is_null() {
        return None;
    }
    let count = (len - bytes.len()).min(CHUNK);
    bytes.extend_from_slice(std::slice::from_raw_parts(p.add(bytes.len()), count));
    let _ = GlobalUnlock(h);
    Some(bytes.len() == len)
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: The guard is created only after successfully opening the clipboard.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

#[derive(Default, Clone, Copy)]
enum Part {
    #[default]
    Text,
    Files,
    Png,
    Dib(u32),
}

#[derive(Default)]
pub(crate) struct Snapshot {
    sequence: Option<u32>,
    offered: bool,
    part: Part,
    text: Vec<u8>,
    files: Vec<u8>,
    image: Vec<u8>,
}

fn retry_open<T>(mut open: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + Duration::from_millis(160);
    loop {
        if let Some(guard) = open() {
            return Some(guard);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return None;
        }
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
    }
}

impl Snapshot {
    pub fn read(hwnd: HWND, deferred: impl FnOnce()) -> Option<ClipboardContent> {
        let mut snapshot = Self::default();
        {
            let guard = Open::read(hwnd)?;
            let png = png_format();
            // SAFETY: Only format availability is queried while holding the clipboard.
            let mixed = png == 0 || [png, CF_HDROP.0 as u32, CF_DIB.0 as u32, CF_DIBV5.0 as u32].into_iter().any(|format| unsafe { IsClipboardFormatAvailable(format).is_ok() });
            // SAFETY: The guard still owns the clipboard while checking for text.
            snapshot.offered = mixed || unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_ok() };
            if mixed {
                // SAFETY: The guard holds the clipboard open until the initial sequence is captured.
                snapshot.sequence = Some(unsafe { GetClipboardSequenceNumber() });
            } else {
                snapshot.step(&guard)?;
                if snapshot.text.len() <= 64 * 1024 {
                    drop(guard);
                    return Some(snapshot.convert());
                }
            }
        }
        deferred();
        while !snapshot.step(&Open::read(hwnd)?)? {}
        Some(snapshot.convert())
    }

    fn step(&mut self, guard: &Open) -> Option<bool> {
        // SAFETY: The sequence is queried while holding the clipboard open.
        let sequence = unsafe { GetClipboardSequenceNumber() };
        if self.sequence.is_some_and(|s| s != sequence) {
            return None;
        }
        let (format, bytes, limit) = match self.part {
            Part::Text => (CF_UNICODETEXT.0 as u32, &mut self.text, TEXT_LIMIT * 2 + 16),
            Part::Files => (CF_HDROP.0 as u32, &mut self.files, (2 << 20) + 64),
            Part::Png => (png_format(), &mut self.image, IMAGE_LIMIT),
            Part::Dib(format) => (format, &mut self.image, IMAGE_LIMIT),
        };
        let copied = guard.copy(format, bytes, limit);
        // SAFETY: A delayed renderer may have populated the clipboard in GetClipboardData.
        self.sequence = Some(unsafe { GetClipboardSequenceNumber() });
        match copied {
            Some(false) => return Some(false),
            None => bytes.clear(),
            Some(true) => {}
        }
        self.part = match self.part {
            Part::Text => Part::Files,
            Part::Files => Part::Png,
            Part::Png if png_dimensions(bytes).is_some() => return Some(true),
            Part::Png => {
                self.image = Vec::new();
                Part::Dib(guard.dib_format())
            }
            Part::Dib(_) => return Some(true),
        };
        Some(false)
    }

    pub fn convert(self) -> ClipboardContent {
        let text = decode_text(&self.text, TEXT_LIMIT);
        let files = paths(&self.files).unwrap_or_default();
        let png = if matches!(self.part, Part::Png) { Some(self.image) } else { encode_dib(&self.image) };
        let failed = self.offered && text.is_none() && files.is_empty() && png.is_none();
        ClipboardContent { text, files, png, failed }
    }
}

fn decode_text(bytes: &[u8], limit: usize) -> Option<String> {
    if bytes.len() < 2 {
        return None;
    }
    let units = bytes.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).take_while(|&v| v != 0);
    let mut out = String::with_capacity((bytes.len() / 2).min(limit));
    for unit in char::decode_utf16(units) {
        let ch = unit.unwrap_or(char::REPLACEMENT_CHARACTER);
        if out.len() + ch.len_utf8() > limit {
            return None;
        }
        out.push(ch);
    }
    Some(out)
}

fn paths(bytes: &[u8]) -> Option<Vec<PathBuf>> {
    use windows::Win32::Globalization::{MultiByteToWideChar, CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};
    let offset = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    if offset < 20 {
        return None;
    }
    let wide = bytes.get(16..20)?.iter().any(|&b| b != 0);
    let data = bytes.get(offset..)?;
    let units: Vec<u16> = if wide {
        data.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect()
    } else {
        let mut buf = vec![0; data.len()];
        // SAFETY: The input and destination lengths fit i32 and are supplied by distinct bounded slices.
        let count = unsafe { MultiByteToWideChar(CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), data, Some(&mut buf)) };
        buf.truncate(count as usize);
        buf
    };
    let mut out = Vec::new();
    for path in units.split(|&v| v == 0) {
        if path.is_empty() {
            return Some(out);
        }
        if out.len() >= 4096 || path.len() > 32767 {
            return None;
        }
        out.push(OsString::from_wide(path).into());
    }
    None
}

fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
        return None;
    }
    let w = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
    let h = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
    (w > 0 && h > 0 && w.checked_mul(h)? as usize <= PIXEL_LIMIT).then_some((w, h))
}

pub fn set_text(hwnd: HWND, s: &str) -> bool {
    let bytes = s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<_>>();
    let Some(_guard) = Open::write(hwnd) else {
        return false;
    };
    // SAFETY: The guard owns the clipboard and the encoded bytes remain live until copied.
    unsafe { EmptyClipboard().is_ok() && put(CF_UNICODETEXT.0 as u32, &bytes) }
}

fn png_format() -> u32 {
    // SAFETY: The registered name is a static UTF-16 string.
    unsafe { RegisterClipboardFormatW(w!("PNG")) }
}

fn encode_dib(bytes: &[u8]) -> Option<Vec<u8>> {
    let im = from_dib(bytes)?;
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, im.width, im.height);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(&im.rgba).ok()?;
    writer.finish().ok()?;
    Some(png)
}

fn dib(bytes: &[u8]) -> Option<Vec<u8>> {
    png_dimensions(bytes)?;
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let (w, h) = (reader.info().width, reader.info().height);
    let n = w.checked_mul(h)?.checked_mul(4)?;
    if n as usize > PIXEL_LIMIT * 4 {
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
    let Some(_guard) = Open::write(hwnd) else {
        return false;
    };
    let format = png_format();
    // SAFETY: Both byte slices are live and ownership transfers only for successful writes.
    unsafe { format != 0 && EmptyClipboard().is_ok() && put(format, png) && put(CF_DIBV5.0 as u32, &bytes) }
}
#[cfg(test)]
mod tests;
