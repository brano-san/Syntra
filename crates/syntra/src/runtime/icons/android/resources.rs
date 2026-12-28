use super::{svg, Error, Files, Result};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

const MAX_VALUES_BYTES: usize = 2 << 20;
const MAX_FILES: usize = 4096;
const COMMON_VALUES: [&str; 5] = ["colors.xml", "icons.xml", "drawables.xml", "aliases.xml", "ic_launcher_background.xml"];

pub(super) fn root(path: &Path) -> PathBuf {
    let dir = path.parent().unwrap_or(Path::new(""));
    if matches!(kind(dir), "drawable" | "mipmap" | "color") {
        dir.parent().unwrap_or(Path::new("")).to_owned()
    } else {
        dir.to_owned()
    }
}

fn kind(path: &Path) -> &str {
    path.file_name().and_then(|s| s.to_str()).unwrap_or_default().split('-').next().unwrap_or_default()
}

fn priority(dir: &Path) -> (u8, u8, u32) {
    let mut density = 7;
    let mut uncommon = 0;
    let mut version = 0;
    let name = dir.file_name().and_then(|s| s.to_str()).unwrap_or_default();
    for q in name.split('-').skip(1) {
        match q {
            "anydpi" => density = 0,
            "xxxhdpi" => density = 1,
            "xxhdpi" => density = 2,
            "xhdpi" => density = 3,
            "hdpi" => density = 4,
            "mdpi" => density = 5,
            "ldpi" => density = 6,
            "nodpi" => {}
            _ => {
                if let Some(api) = q.strip_prefix('v').and_then(|n| n.parse::<u32>().ok()) {
                    version = api;
                } else {
                    uncommon = 1;
                }
            }
        }
    }
    (uncommon, density, u32::MAX - version)
}

fn allowed(reference: &str) -> Option<(&str, &str)> {
    let (kind, name) = reference.strip_prefix('@')?.split_once('/')?;
    (matches!(kind, "drawable" | "mipmap" | "color") && !name.is_empty() && name.len() <= 128 && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')).then_some((kind, name))
}

pub(super) struct Resources<'a> {
    pub files: &'a mut Files,
    root: PathBuf,
    directories: Option<Vec<PathBuf>>,
    files_by_name: BTreeMap<String, Vec<PathBuf>>,
    indexed: HashSet<String>,
    incomplete: Vec<PathBuf>,
    values: BTreeMap<String, String>,
    sources: Option<std::vec::IntoIter<PathBuf>>,
    value_bytes: usize,
    remaining: usize,
    pub values_limit: usize,
}

impl<'a> Resources<'a> {
    pub fn new(files: &'a mut Files, res: &Path) -> Self {
        Self { files, root: res.to_owned(), directories: None, files_by_name: BTreeMap::new(), indexed: HashSet::new(), incomplete: Vec::new(), values: BTreeMap::new(), sources: None, value_bytes: MAX_VALUES_BYTES, remaining: MAX_FILES, values_limit: 48 }
    }

    fn dirs(&mut self, wanted: &str) -> Vec<PathBuf> {
        if self.directories.is_none() {
            let mut dirs = self.files.list(&self.root);
            dirs.sort_by_cached_key(|dir| (priority(dir), dir.clone()));
            self.directories = Some(dirs);
        }
        self.directories.iter().flatten().filter(|dir| kind(dir) == wanted).take(16).cloned().collect()
    }

    fn index(&mut self, wanted: &str) {
        if !self.indexed.insert(wanted.to_string()) {
            return;
        }
        for dir in self.dirs(wanted) {
            let entries = self.files.list(&dir);
            if entries.is_empty() || entries.len() >= 512 || entries.len() > self.remaining {
                self.incomplete.push(dir);
                continue;
            }
            for path in entries {
                self.remaining -= 1;
                if !matches!(path.extension().and_then(|s| s.to_str()), Some("xml" | "png" | "webp" | "jpg" | "jpeg" | "gif")) {
                    continue;
                }
                let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { continue };
                self.files_by_name.entry(format!("@{wanted}/{stem}")).or_default().push(path);
            }
        }
    }

    fn value_sources(&mut self) -> std::vec::IntoIter<PathBuf> {
        let mut pending = Vec::new();
        for dir in self.dirs("values") {
            let mut sources = self.files.list(&dir);
            if sources.is_empty() || sources.len() >= 512 {
                sources = COMMON_VALUES.map(|file| dir.join(file)).into_iter().filter(|file| self.files.exists(file)).collect();
            }
            sources.sort_by_cached_key(|s| (COMMON_VALUES.iter().position(|name| s.ends_with(name)).unwrap_or(COMMON_VALUES.len()), s.clone()));
            let remaining = self.values_limit - pending.len();
            pending.extend(sources.into_iter().filter(|f| f.extension().is_some_and(|ext| ext == "xml")).take(remaining));
            if pending.len() == self.values_limit {
                break;
            }
        }
        pending.into_iter()
    }

    fn alias(&mut self, key: &str) -> Result<String> {
        if self.sources.is_none() {
            self.sources = Some(self.value_sources());
        }
        while !self.values.contains_key(key) && self.value_bytes > 0 && self.values.len() < 4096 {
            let Some(file) = self.sources.as_mut().and_then(Iterator::next) else { break };
            let Ok(bytes) = self.files.read(&file, self.value_bytes.min(svg::MAX_XML)) else { continue };
            self.value_bytes -= bytes.len();
            let Ok(doc) = svg::document(&bytes) else { continue };
            let root = doc.root_element();
            if !root.has_tag_name("resources") {
                continue;
            }
            for n in root.children().filter(|n| n.is_element()) {
                let kind = match n.tag_name().name() {
                    "item" => n.attribute("type").unwrap_or_default(),
                    other => other,
                };
                if !matches!(kind, "color" | "drawable" | "mipmap") {
                    continue;
                }
                let (Some(name), Some(value)) = (n.attribute("name"), n.text().map(str::trim)) else { continue };
                if name.len() <= 128 && value.len() <= 160 && value.starts_with(['#', '@']) {
                    self.values.entry(format!("@{kind}/{name}")).or_insert_with(|| value.to_owned());
                }
            }
        }
        self.values.get(key).cloned().ok_or(Error::InvalidData)
    }

    pub fn resolve(&mut self, value: &str) -> Result<(String, Vec<PathBuf>)> {
        let mut name = value.trim().to_owned();
        for _ in 0..12 {
            if name.starts_with('#') || name.starts_with("@android:color/") {
                return Ok((name, Vec::new()));
            }
            let (wanted, stem) = allowed(&name).ok_or(Error::InvalidData)?;
            self.index(wanted);
            let mut files = self.files_by_name.get(&name).cloned().unwrap_or_default();
            for dir in self.incomplete.iter().filter(|d| kind(d) == wanted) {
                for ext in ["xml", "png", "webp", "jpg", "jpeg", "gif"] {
                    let path = dir.join(stem).with_extension(ext);
                    if self.files.exists(&path) {
                        files.push(path);
                    }
                }
            }
            if !files.is_empty() {
                files.sort_by_cached_key(|path| {
                    let (other, density, version) = priority(path.parent().unwrap_or(Path::new("")));
                    let bitmap = path.extension().is_none_or(|ext| ext != "xml");
                    (other, bitmap, density, version, path.clone())
                });
                return Ok((name, files));
            }
            match self.alias(&name) {
                Ok(alias) => name = alias,
                Err(e) => {
                    for dir in self.dirs(wanted).into_iter().take(6) {
                        self.files.missing_layer(&dir.join(stem));
                    }
                    return Err(e);
                }
            }
        }
        Err(Error::InvalidData)
    }
}
