use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
pub const ICONS: &[u8] = include_bytes!("../assets/SyntraIcons.ttf");
const WEIGHT_REGULAR: c_int = 80;
const WEIGHT_SEMIBOLD: c_int = 180;

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct FontFile {
    pub path: PathBuf,
    pub index: u32,
}

pub type Pair = [FontFile; 4];
pub fn map_file(path: &Path) -> Option<&'static [u8]> {
    static MAPS: Mutex<Vec<(PathBuf, &'static [u8])>> = Mutex::new(Vec::new());
    let mut maps = MAPS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, data)) = maps.iter().find(|(p, _)| p == path) {
        return Some(data);
    }
    if maps.len() >= 192 {
        return None;
    }
    let file = File::open(path).ok()?;
    let len = usize::try_from(file.metadata().ok()?.len()).ok().filter(|&n| (12..=96 << 20).contains(&n))?;
    // SAFETY: The open regular font file spans len bytes and is mapped read-only.
    let ptr = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, file.as_raw_fd(), 0) };
    if ptr == libc::MAP_FAILED {
        return None;
    }
    // SAFETY: The checked mapping remains cached for the process lifetime.
    let data: &'static [u8] = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
    maps.push((path.to_owned(), data));
    Some(data)
}

#[repr(C)]
pub(crate) struct FcFontSet {
    nfont: c_int,
    sfont: c_int,
    fonts: *mut *mut c_void,
}

library_api! { Api, "libfontconfig.so.1", {
        init = c"FcInitLoadConfigAndFonts": fn() -> *mut c_void;
        pattern_create = c"FcPatternCreate": fn() -> *mut c_void;
        pattern_destroy = c"FcPatternDestroy": fn(*mut c_void);
        add_string = c"FcPatternAddString": fn(*mut c_void, *const c_char, *const u8) -> c_int;
        add_integer = c"FcPatternAddInteger": fn(*mut c_void, *const c_char, c_int) -> c_int;
        add_bool = c"FcPatternAddBool": fn(*mut c_void, *const c_char, c_int) -> c_int;
        get_string = c"FcPatternGetString": fn(*mut c_void, *const c_char, c_int, *mut *const u8) -> c_int;
        get_integer = c"FcPatternGetInteger": fn(*mut c_void, *const c_char, c_int, *mut c_int) -> c_int;
        get_bool = c"FcPatternGetBool": fn(*mut c_void, *const c_char, c_int, *mut c_int) -> c_int;
        config_substitute = c"FcConfigSubstitute": fn(*mut c_void, *mut c_void, c_int) -> c_int;
        default_substitute = c"FcDefaultSubstitute": fn(*mut c_void);
        font_match = c"FcFontMatch": fn(*mut c_void, *mut c_void, *mut c_int) -> *mut c_void;
        font_sort = c"FcFontSort": fn(*mut c_void, *mut c_void, c_int, *mut *mut c_void, *mut c_int) -> *mut FcFontSet;
        font_list = c"FcFontList": fn(*mut c_void, *mut c_void, *mut c_void) -> *mut FcFontSet;
        font_set_destroy = c"FcFontSetDestroy": fn(*mut FcFontSet);
        object_set_create = c"FcObjectSetCreate": fn() -> *mut c_void;
        object_set_add = c"FcObjectSetAdd": fn(*mut c_void, *const c_char) -> c_int;
        object_set_destroy = c"FcObjectSetDestroy": fn(*mut c_void);
        config_destroy = c"FcConfigDestroy": fn(*mut c_void);
    }
}

pub struct Fontconfig {
    api: &'static Api,
    config: *mut c_void,
}

fn key(s: &str) -> *const c_char {
    s.as_ptr() as *const c_char
}

const FAMILY: &str = "family\0";
const FAMILYLANG: &str = "familylang\0";
const FILE: &str = "file\0";
const INDEX: &str = "index\0";
const WEIGHT: &str = "weight\0";
const SLANT: &str = "slant\0";
const OUTLINE: &str = "outline\0";
const COLOR: &str = "color\0";
const FONTFORMAT: &str = "fontformat\0";
impl Drop for Fontconfig {
    fn drop(&mut self) {
        // SAFETY: This owner releases its live Fontconfig allocation exactly once.
        unsafe { (self.api.config_destroy)(self.config) }
    }
}

struct Pattern<'a>(&'a Api, *mut c_void);

impl Drop for Pattern<'_> {
    fn drop(&mut self) {
        // SAFETY: This owner releases its live Fontconfig allocation exactly once.
        unsafe { (self.0.pattern_destroy)(self.1) }
    }
}

impl Fontconfig {
    pub fn load() -> Option<Self> {
        static API: OnceLock<Option<Api>> = OnceLock::new();
        let api = API.get_or_init(Api::load).as_ref()?;
        // SAFETY: The loaded Fontconfig initializer takes no arguments.
        let config = unsafe { (api.init)() };
        (!config.is_null()).then(|| Self { api, config })
    }

    fn string(&self, p: *mut c_void, obj: &str, n: c_int) -> Option<&[u8]> {
        let mut s = std::ptr::null();
        // SAFETY: The live Fontconfig API receives valid owned handles and call-scoped pointers.
        let found = unsafe { (self.api.get_string)(p, key(obj), n, &mut s) } == 0 && !s.is_null();
        // SAFETY: Fontconfig owns this successful string lookup while the pattern is alive.
        found.then(|| unsafe { CStr::from_ptr(s as *const c_char) }.to_bytes())
    }

    fn integer(&self, p: *mut c_void, obj: &str) -> Option<c_int> {
        let mut v = 0;
        // SAFETY: The live Fontconfig API receives valid owned handles and call-scoped pointers.
        (unsafe { (self.api.get_integer)(p, key(obj), 0, &mut v) } == 0).then_some(v)
    }

    fn boolean(&self, p: *mut c_void, obj: &str) -> Option<bool> {
        let mut v = 0;
        // SAFETY: The live Fontconfig API receives valid owned handles and call-scoped pointers.
        (unsafe { (self.api.get_bool)(p, key(obj), 0, &mut v) } == 0).then_some(v != 0)
    }

    fn file(&self, p: *mut c_void) -> Option<FontFile> {
        let path = PathBuf::from(std::ffi::OsStr::from_bytes(self.string(p, FILE, 0)?));
        Some(FontFile { path, index: self.integer(p, INDEX).unwrap_or(0) as u32 })
    }

    fn pattern(&self) -> Option<Pattern<'_>> {
        // SAFETY: The live Fontconfig API receives valid owned handles and call-scoped pointers.
        let raw = unsafe { (self.api.pattern_create)() };
        (!raw.is_null()).then(|| Pattern(self.api, raw))
    }

    fn query(&self, family: &str, weight: c_int, italic: bool) -> Option<Pattern<'_>> {
        let name = CString::new(family).ok()?;
        let p = self.pattern()?;
        // SAFETY: The live Fontconfig API receives valid owned handles and call-scoped pointers.
        unsafe {
            if (self.api.add_string)(p.1, key(FAMILY), name.as_ptr() as *const u8) == 0
                || (self.api.add_integer)(p.1, key(WEIGHT), weight) == 0
                || (self.api.add_integer)(p.1, key(SLANT), if italic { 100 } else { 0 }) == 0
                || (self.api.add_bool)(p.1, key(OUTLINE), 1) == 0
                || (self.api.config_substitute)(self.config, p.1, 0) == 0
            {
                return None;
            }
            (self.api.default_substitute)(p.1);
        }
        Some(p)
    }

    fn matched(&self, family: &str, weight: c_int, italic: bool, exact: bool) -> Option<FontFile> {
        let q = self.query(family, weight, italic)?;
        let mut result = 0;
        // SAFETY: The live Fontconfig API receives valid owned handles and call-scoped pointers.
        let raw = unsafe { (self.api.font_match)(self.config, q.1, &mut result) };
        if raw.is_null() {
            return None;
        }
        let m = Pattern(self.api, raw);
        let named = (0..).map_while(|n| self.string(m.1, FAMILY, n)).any(|f| f.eq_ignore_ascii_case(family.as_bytes()));
        if exact && !named {
            return None;
        }
        self.file(m.1)
    }

    pub fn family(&self, family: &str, exact: bool) -> Option<Pair> {
        let pick = |weight, italic| self.matched(family, weight, italic, exact);
        let regular = pick(WEIGHT_REGULAR, false)?;
        let bold = pick(WEIGHT_SEMIBOLD, false).unwrap_or_else(|| regular.clone());
        let italic = pick(WEIGHT_REGULAR, true).unwrap_or_else(|| regular.clone());
        let both = pick(WEIGHT_SEMIBOLD, true).unwrap_or_else(|| bold.clone());
        Some([regular, bold, italic, both])
    }

    pub fn fallback(&self) -> Vec<FontFile> {
        let Some(q) = self.query("sans-serif", WEIGHT_REGULAR, false) else { return Vec::new() };
        let mut result = 0;
        // SAFETY: The live Fontconfig API receives valid owned handles and call-scoped pointers.
        let set = unsafe { (self.api.font_sort)(self.config, q.1, 1, std::ptr::null_mut(), &mut result) };
        // SAFETY: The font set owns its nfont entries until FcFontSetDestroy.
        let Some(fonts) = (unsafe { set.as_ref() }) else { return Vec::new() };
        let mut out: Vec<FontFile> = Vec::new();
        let mut colored: Vec<FontFile> = Vec::new();
        for p in Self::patterns(fonts) {
            let sfnt = matches!(self.string(p, FONTFORMAT, 0), Some(b"TrueType" | b"CFF"));
            let color = self.boolean(p, COLOR) == Some(true);
            if !sfnt || (self.boolean(p, OUTLINE) == Some(false) && !color) {
                continue;
            }
            let Some(f) = self.file(p).filter(|f| !out.contains(f) && !colored.contains(f)) else { continue };
            if color {
                colored.push(f);
            } else {
                out.push(f);
            }
        }
        // SAFETY: This owner releases its live Fontconfig allocation exactly once.
        unsafe { (self.api.font_set_destroy)(set) };
        colored.extend(out);
        colored.truncate(128);
        colored
    }

    fn patterns(set: &FcFontSet) -> impl Iterator<Item = *mut c_void> + '_ {
        // SAFETY: The font set owns its nfont entries until FcFontSetDestroy.
        let fonts: &[*mut c_void] = if set.nfont <= 0 || set.fonts.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(set.fonts, set.nfont as usize) } };
        fonts.iter().copied()
    }

    pub fn families(&self) -> Vec<String> {
        let Some(p) = self.pattern() else { return Vec::new() };
        // SAFETY: The live Fontconfig API receives valid owned handles and call-scoped pointers.
        let os = unsafe { (self.api.object_set_create)() };
        if os.is_null() {
            return Vec::new();
        }
        // SAFETY: The live Fontconfig API receives valid owned handles and call-scoped pointers.
        let set = unsafe {
            let ready = (self.api.add_bool)(p.1, key(OUTLINE), 1) != 0 && [FAMILY, FAMILYLANG, FONTFORMAT].iter().all(|obj| (self.api.object_set_add)(os, key(obj)) != 0);
            let set = ready.then(|| (self.api.font_list)(self.config, p.1, os));
            (self.api.object_set_destroy)(os);
            set.filter(|set| !set.is_null())
        };
        let Some(set) = set else { return Vec::new() };
        let mut out = Vec::new();
        // SAFETY: The live Fontconfig API receives valid owned handles and call-scoped pointers.
        for pat in Self::patterns(unsafe { &*set }) {
            if !matches!(self.string(pat, FONTFORMAT, 0), Some(b"TrueType" | b"CFF")) {
                continue;
            }
            for n in 0.. {
                let Some(name) = self.string(pat, FAMILY, n) else { break };
                let lang = self.string(pat, FAMILYLANG, n);
                if lang.is_none_or(|l| l == b"en") {
                    out.push(String::from_utf8_lossy(name).into_owned());
                }
            }
        }
        // SAFETY: The live Fontconfig API receives valid owned handles and call-scoped pointers.
        unsafe {
            (self.api.font_set_destroy)(set);
        }
        out.retain(|s| !s.is_empty());
        out.sort_by_key(|s| s.to_lowercase());
        out.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        out
    }
}
