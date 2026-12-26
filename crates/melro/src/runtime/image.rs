use super::ports::{Error, Result};
use melro_ui::effect::DecodedImage;

const LIMIT: usize = 64 << 20;

pub fn decode(bytes: &[u8], side: u32) -> Result<DecodedImage> {
    if bytes.len() > LIMIT {
        return Err(Error::TooLarge);
    }
    if side == 0 {
        return Err(Error::InvalidData);
    }
    let format = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        "jpeg"
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "gif"
    } else if bytes.starts_with(b"\0\0\x01\0") {
        "ico"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "webp"
    } else {
        return Err(Error::Unsupported);
    };
    native::decode(bytes, side, format)
}

pub(super) fn dimensions((w, h): (u32, u32), side: u32) -> Result<(u32, u32)> {
    if w == 0 || h == 0 {
        return Err(Error::InvalidData);
    }
    let pixels = u64::from(w) * u64::from(h);
    if pixels > 64_000_000 || pixels * 4 > LIMIT as u64 {
        return Err(Error::TooLarge);
    }
    let longest = w.max(h);
    let scale = |v: u32| ((u64::from(v) * u64::from(side.min(longest)) + u64::from(longest / 2)) / u64::from(longest)).max(1) as u32;
    Ok((scale(w), scale(h)))
}

type WebpInfo = unsafe extern "C" fn(*const u8, usize, *mut i32, *mut i32) -> i32;
type WebpDecode = unsafe extern "C" fn(*const u8, usize, *mut u8, usize, i32) -> *mut std::ffi::c_void;

fn webp(bytes: &[u8], side: u32, info: WebpInfo, decode: WebpDecode) -> Result<DecodedImage> {
    let (mut w, mut h) = (0, 0);
    // SAFETY: Both libwebp calls use the same immutable slice and the checked full-size output buffer.
    unsafe {
        if info(bytes.as_ptr(), bytes.len(), &mut w, &mut h) == 0 {
            return Err(Error::InvalidData);
        }
        let original = (w as u32, h as u32);
        let (width, height) = dimensions(original, side)?;
        let mut rgba = vec![0; (w * h * 4) as usize];
        if decode(bytes.as_ptr(), bytes.len(), rgba.as_mut_ptr(), rgba.len(), w * 4).is_null() {
            return Err(Error::InvalidData);
        }
        if original != (width, height) {
            for y in 0..height {
                for x in 0..width {
                    let index = ((y as u64 * h as u64 / height as u64 * w as u64 + x as u64 * w as u64 / width as u64) * 4) as usize;
                    rgba.copy_within(index..index + 4, ((y * width + x) * 4) as usize);
                }
            }
            rgba.truncate((width * height * 4) as usize);
            rgba.shrink_to_fit();
        }
        Ok(DecodedImage { width, height, original, rgba })
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};

    type Ptr = *mut c_void;
    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    const FACTORY: Guid = Guid(0xcacaf262, 0x9370, 0x4615, [0xa1, 0x3b, 0x9f, 0x55, 0x39, 0xda, 0x4c, 0x0a]);
    const IID: Guid = Guid(0xec5ec8a9, 0xc395, 0x4314, [0x9c, 0x77, 0x54, 0xd7, 0xa9, 0x35, 0xff, 0x70]);
    const RGBA: Guid = Guid(0xf5c7ad2d, 0x6a8d, 0x43dd, [0xa7, 0xa8, 0xa2, 0x99, 0x35, 0x26, 0x1a, 0xe9]);

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: Ptr, flags: u32) -> i32;
        fn CoUninitialize();
        fn CoCreateInstance(class: *const Guid, outer: Ptr, context: u32, iid: *const Guid, result: *mut Ptr) -> i32;
    }
    #[link(name = "shlwapi")]
    unsafe extern "system" {
        fn SHCreateMemStream(data: *const u8, len: u32) -> Ptr;
    }
    #[link(name = "windowscodecs")]
    unsafe extern "system" {
        fn WICConvertBitmapSource(format: *const Guid, source: Ptr, result: *mut Ptr) -> i32;
    }

    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: Each successful initialization is balanced on this worker thread.
            unsafe { CoUninitialize() }
        }
    }

    struct Com(Ptr);
    impl Com {
        fn new(ptr: Ptr) -> Result<Self> {
            if ptr.is_null() {
                Err(Error::InvalidData)
            } else {
                Ok(Self(ptr))
            }
        }
        fn create(f: impl FnOnce(*mut Ptr) -> i32) -> Result<Self> {
            let mut ptr = null_mut();
            check(f(&mut ptr))?;
            Self::new(ptr)
        }
        unsafe fn slot(&self, index: usize) -> Ptr {
            // SAFETY: The caller selects a method within the live interface's COM vtable.
            unsafe { (*self.0.cast::<*const Ptr>()).add(index).read() }
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            // SAFETY: Slot two is IUnknown::Release and the wrapper owns one reference.
            unsafe {
                let release: unsafe extern "system" fn(Ptr) -> u32 = std::mem::transmute(self.slot(2));
                release(self.0);
            }
        }
    }

    fn check(hr: i32) -> Result<()> {
        if hr < 0 {
            Err(Error::Service(format!("WIC 0x{hr:08x}")))
        } else {
            Ok(())
        }
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(name: *const u16, file: Ptr, flags: u32) -> Ptr;
        fn GetProcAddress(library: Ptr, name: *const std::ffi::c_char) -> Ptr;
        fn FreeLibrary(library: Ptr) -> i32;
    }

    struct Library(Ptr);
    impl Drop for Library {
        fn drop(&mut self) {
            // SAFETY: Library owns one successful LoadLibraryExW reference.
            unsafe {
                FreeLibrary(self.0);
            }
        }
    }

    fn fallback(bytes: &[u8], side: u32) -> Result<DecodedImage> {
        use std::os::windows::ffi::OsStrExt;
        let path = match std::env::var_os("MELRO_WEBP_DLL") {
            Some(path) if std::path::Path::new(&path).is_absolute() => path,
            Some(_) => return Err(Error::InvalidData),
            None => "libwebp.dll".into(),
        };
        let name: Vec<_> = path.encode_wide().chain([0]).collect();
        // SAFETY: Restrict DLL lookup to the application and System32, and retain the handle while using both checked libwebp exports.
        unsafe {
            let raw = LoadLibraryExW(name.as_ptr(), null_mut(), 0x900);
            if raw.is_null() {
                return Err(Error::Unsupported);
            }
            let library = Library(raw);
            let info = GetProcAddress(library.0, c"WebPGetInfo".as_ptr());
            let decode = GetProcAddress(library.0, c"WebPDecodeRGBAInto".as_ptr());
            if info.is_null() || decode.is_null() {
                return Err(Error::Unsupported);
            }
            webp(bytes, side, std::mem::transmute::<Ptr, WebpInfo>(info), std::mem::transmute::<Ptr, WebpDecode>(decode))
        }
    }

    pub(super) fn decode(bytes: &[u8], side: u32, format: &str) -> Result<DecodedImage> {
        match wic(bytes, side) {
            Err(Error::Service(_)) if format == "webp" => fallback(bytes, side),
            result => result,
        }
    }

    fn wic(bytes: &[u8], side: u32) -> Result<DecodedImage> {
        // SAFETY: COM pointers stay on this thread, WIC slots match their declared interfaces and CopyPixels receives the checked RGBA allocation.
        unsafe {
            check(CoInitializeEx(null_mut(), 0))?;
            let _apartment = Apartment;
            let factory = Com::create(|out| CoCreateInstance(&FACTORY, null_mut(), 1, &IID, out))?;
            let stream = Com::new(SHCreateMemStream(bytes.as_ptr(), bytes.len() as u32))?;
            let decoder_from_stream: unsafe extern "system" fn(Ptr, Ptr, *const Guid, u32, *mut Ptr) -> i32 = std::mem::transmute(factory.slot(4));
            let decoder = Com::create(|out| decoder_from_stream(factory.0, stream.0, null(), 0, out))?;
            let get_frame: unsafe extern "system" fn(Ptr, u32, *mut Ptr) -> i32 = std::mem::transmute(decoder.slot(13));
            let frame = Com::create(|out| get_frame(decoder.0, 0, out))?;
            let size: unsafe extern "system" fn(Ptr, *mut u32, *mut u32) -> i32 = std::mem::transmute(frame.slot(3));
            let mut original = (0, 0);
            check(size(frame.0, &mut original.0, &mut original.1))?;
            let (width, height) = dimensions(original, side)?;
            let source = if (width, height) == original {
                frame
            } else {
                let scaler: unsafe extern "system" fn(Ptr, *mut Ptr) -> i32 = std::mem::transmute(factory.slot(11));
                let scaled = Com::create(|out| scaler(factory.0, out))?;
                let init: unsafe extern "system" fn(Ptr, Ptr, u32, u32, u32) -> i32 = std::mem::transmute(scaled.slot(8));
                check(init(scaled.0, frame.0, width, height, 3))?;
                scaled
            };
            let converted = Com::create(|out| WICConvertBitmapSource(&RGBA, source.0, out))?;
            let copy: unsafe extern "system" fn(Ptr, Ptr, u32, u32, *mut u8) -> i32 = std::mem::transmute(converted.slot(7));
            let mut rgba = vec![0; (width * height * 4) as usize];
            check(copy(converted.0, null_mut(), width * 4, rgba.len() as u32, rgba.as_mut_ptr()))?;
            Ok(DecodedImage { width, height, original, rgba })
        }
    }
}

#[cfg(target_os = "linux")]
mod native {
    use super::*;
    use std::ffi::{c_void, c_char};
    use std::ptr::null_mut;

    type Ptr = *mut c_void;
    #[link(name = "gdk_pixbuf-2.0")]
    unsafe extern "C" {
        fn gdk_pixbuf_loader_new_with_type(name: *const c_char, error: Ptr) -> Ptr;
        fn gdk_pixbuf_loader_write(loader: Ptr, data: *const u8, len: usize, error: Ptr) -> i32;
        fn gdk_pixbuf_loader_close(loader: Ptr, error: Ptr) -> i32;
        fn gdk_pixbuf_loader_get_pixbuf(loader: Ptr) -> Ptr;
        fn gdk_pixbuf_loader_set_size(loader: Ptr, width: i32, height: i32);
        fn gdk_pixbuf_get_width(pixbuf: Ptr) -> i32;
        fn gdk_pixbuf_get_height(pixbuf: Ptr) -> i32;
        fn gdk_pixbuf_get_rowstride(pixbuf: Ptr) -> i32;
        fn gdk_pixbuf_get_n_channels(pixbuf: Ptr) -> i32;
        fn gdk_pixbuf_get_pixels(pixbuf: Ptr) -> *const u8;
    }
    #[link(name = "gobject-2.0")]
    unsafe extern "C" {
        fn g_signal_connect_data(object: Ptr, signal: *const c_char, callback: extern "C" fn(Ptr, i32, i32, Ptr), data: Ptr, destroy: Ptr, flags: i32) -> u64;
        fn g_object_unref(object: Ptr);
    }
    #[link(name = "webp")]
    unsafe extern "C" {
        fn WebPGetInfo(data: *const u8, len: usize, width: *mut i32, height: *mut i32) -> i32;
        fn WebPDecodeRGBAInto(data: *const u8, len: usize, buffer: *mut u8, size: usize, stride: i32) -> Ptr;
    }
    struct Loader(Ptr);
    impl Drop for Loader {
        fn drop(&mut self) {
            // SAFETY: Loader owns a non-null GObject reference.
            unsafe { g_object_unref(self.0) }
        }
    }

    struct Size {
        original: (u32, u32),
        side: u32,
    }
    extern "C" fn resize(loader: Ptr, w: i32, h: i32, data: Ptr) {
        // SAFETY: Signal data points to the Size held by decode until the loader is released.
        let size = unsafe { &mut *data.cast::<Size>() };
        size.original = (w as u32, h as u32);
        let (w, h) = dimensions(size.original, size.side).unwrap_or((1, 1));
        // SAFETY: GdkPixbuf invokes this callback synchronously during size negotiation.
        unsafe { gdk_pixbuf_loader_set_size(loader, w as i32, h as i32) }
    }

    pub(super) fn decode(bytes: &[u8], side: u32, format: &str) -> Result<DecodedImage> {
        let name = match format {
            "gif" => c"gif",
            "jpeg" => c"jpeg",
            "png" => c"png",
            "ico" => c"ico",
            "webp" => return webp(bytes, side, WebPGetInfo, WebPDecodeRGBAInto),
            _ => return Err(Error::Unsupported),
        };
        let mut size = Size { original: (0, 0), side };
        // SAFETY: The loader is dropped before callback data, and its pixels are borrowed only while it is alive.
        unsafe {
            let raw = gdk_pixbuf_loader_new_with_type(name.as_ptr(), null_mut());
            if raw.is_null() {
                return Err(Error::Unsupported);
            }
            let loader = Loader(raw);
            g_signal_connect_data(loader.0, c"size-prepared".as_ptr(), resize, (&raw mut size).cast(), null_mut(), 0);
            let written = gdk_pixbuf_loader_write(raw, bytes.as_ptr(), bytes.len(), null_mut());
            let closed = gdk_pixbuf_loader_close(raw, null_mut());
            if written == 0 || closed == 0 {
                return Err(Error::InvalidData);
            }
            let original = size.original;
            let (width, height) = dimensions(original, side)?;
            let bitmap = gdk_pixbuf_loader_get_pixbuf(raw);
            if bitmap.is_null() {
                return Err(Error::InvalidData);
            }
            let w = gdk_pixbuf_get_width(bitmap) as u32;
            let h = gdk_pixbuf_get_height(bitmap) as u32;
            dimensions((w, h), side)?;
            let stride = gdk_pixbuf_get_rowstride(bitmap) as usize;
            let channels = gdk_pixbuf_get_n_channels(bitmap) as usize;
            let data = gdk_pixbuf_get_pixels(bitmap);
            if data.is_null() || !matches!(channels, 3 | 4) || stride < w as usize * channels {
                return Err(Error::InvalidData);
            }
            let mut rgba = Vec::with_capacity((width * height * 4) as usize);
            for y in 0..height {
                let row = data.add((y as usize * h as usize / height as usize) * stride);
                for x in 0..width {
                    let pixel = row.add(x as usize * w as usize / width as usize * channels);
                    rgba.extend_from_slice(std::slice::from_raw_parts(pixel, channels));
                    if channels == 3 {
                        rgba.push(255);
                    }
                }
            }
            Ok(DecodedImage { width, height, original, rgba })
        }
    }
}
