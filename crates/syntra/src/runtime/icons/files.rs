use super::*;
use std::io::Read;
use std::path::Component;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Stamp {
    path: PathBuf,
    size: u64,
    modified: u128,
}

fn allowed(path: &Path) -> bool {
    path.as_os_str().len() <= 1024
        && path.components().count() <= 24
        && path.components().all(|c| match c {
            Component::Normal(name) => {
                let Some(name) = name.to_str() else { return false };
                let name = name.to_ascii_lowercase();
                !name.contains([':', '\\'])
                    && !name.ends_with(['.', ' '])
                    && !name.chars().any(char::is_control)
                    && !name.starts_with(".env")
                    && !["credential", "secret", "api_key", "api-key", "apikey", "google-services", "keystore", "password", "service-account", "private_key"].iter().any(|key| name.contains(key))
                    && !name.starts_with("id_rsa")
                    && !name.starts_with("id_ed25519")
                    && !matches!(name.as_str(), ".git" | ".ssh" | ".aws" | ".gnupg" | ".netrc" | ".npmrc" | ".pypirc" | ".codex" | ".claude" | "auth.json" | "secrets.json" | "key.properties" | "local.properties")
                    && !matches!(name.split('.').next(), Some("con" | "aux" | "nul" | "prn" | "conout$" | "conin$"))
                    && !name.starts_with("com").then(|| name.as_bytes().get(3)).flatten().is_some_and(u8::is_ascii_digit)
                    && !name.starts_with("lpt").then(|| name.as_bytes().get(3)).flatten().is_some_and(u8::is_ascii_digit)
            }
            Component::CurDir => true,
            _ => false,
        })
}

fn linked(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

fn stamp(path: &Path, meta: &std::fs::Metadata) -> Stamp {
    Stamp { path: path.to_owned(), size: meta.len(), modified: meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| t.as_nanos()) }
}

pub(super) struct Files {
    root: PathBuf,
    cancel: Cancellation,
    checks: usize,
    lists: usize,
    reads: usize,
    remaining: usize,
    pub(super) dependencies: Vec<Stamp>,
    pub(super) directories: Vec<Stamp>,
    missing: Vec<PathBuf>,
}

impl Files {
    pub(super) fn isolated() -> Self {
        Self { root: PathBuf::new(), cancel: Cancellation::default(), checks: 0, lists: 0, reads: 0, remaining: 0, dependencies: Vec::new(), directories: Vec::new(), missing: Vec::new() }
    }
    pub(super) fn new(root: &Path) -> Result<Self> {
        if !root.is_absolute() || root.components().any(|c| matches!(c, Component::ParentDir) || matches!(c,Component::Prefix(p) if !matches!(p.kind(),std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))) {
            return Err(Error::InvalidData);
        }
        Ok(Self { root: root.to_owned(), cancel: Cancellation::default(), checks: 4096, lists: 192, reads: 256, remaining: 80 << 20, dependencies: Vec::new(), directories: Vec::new(), missing: Vec::new() })
    }

    pub(super) fn with_cancel(mut self, c: &Cancellation) -> Self {
        self.cancel = c.clone();
        self
    }

    fn metadata(&mut self, path: &Path) -> Option<std::fs::Metadata> {
        self.checks = self.checks.checked_sub(1)?;
        if !allowed(path) || self.cancel.check().is_err() {
            return None;
        }
        let mut current = self.root.clone();
        let mut meta = std::fs::symlink_metadata(&current).ok()?;
        if linked(&meta) {
            return None;
        }
        for part in path.components() {
            current.push(part);
            meta = std::fs::symlink_metadata(&current).ok()?;
            if linked(&meta) {
                return None;
            }
        }
        Some(meta)
    }

    pub(super) fn exists(&mut self, path: &Path) -> bool {
        self.metadata(path).is_some_and(|meta| meta.is_dir() || meta.is_file())
    }

    pub(super) fn is_dir(&mut self, path: &Path) -> bool {
        self.metadata(path).is_some_and(|meta| meta.is_dir())
    }

    pub(super) fn list(&mut self, dir: &Path) -> Vec<PathBuf> {
        if self.lists == 0 || self.cancel.check().is_err() || !allowed(dir) {
            return Vec::new();
        }
        self.lists -= 1;
        if let Some(meta) = self.metadata(dir).filter(|m| m.is_dir()) {
            if self.directories.len() < 48 && !self.directories.iter().any(|s| s.path == dir) {
                self.directories.push(stamp(dir, &meta));
            }
        } else {
            return Vec::new();
        }
        syntra_host::icon_entries(&self.root.join(dir)).unwrap_or_default().into_iter().map(|name| dir.join(name)).filter(|p| allowed(p)).collect()
    }

    pub(super) fn read(&mut self, path: &Path, max: usize) -> Result<Vec<u8>> {
        self.cancel.check()?;
        if !allowed(path) {
            return Err(Error::InvalidData);
        }
        self.reads = self.reads.checked_sub(1).ok_or(Error::TooLarge)?;
        let file = syntra_host::icon_file(&self.root.join(path)).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Error::Service(phrase!("The file was moved or deleted. Select an existing image.", "Файл перемещён или удалён. Выберите существующее изображение.").into()),
            _ => Error::from(e),
        })?;
        let meta = file.metadata()?;
        let size = usize::try_from(meta.len()).map_err(|_| Error::TooLarge)?;
        if size > max || size > self.remaining {
            return Err(Error::TooLarge);
        }
        self.remaining -= size;
        let before = stamp(path, &meta);
        let mut data = Vec::with_capacity(size);
        (&file).take(size as u64 + 1).read_to_end(&mut data)?;
        if data.len() != size || stamp(path, &file.metadata()?) != before {
            return Err(Error::InvalidData);
        }
        if !self.dependencies.contains(&before) {
            self.dependencies.push(before);
        }
        Ok(data)
    }

    fn current(&mut self, path: &Path) -> Stamp {
        self.metadata(path).map_or_else(|| Stamp { path: path.to_owned(), size: u64::MAX, modified: 0 }, |m| stamp(path, &m))
    }

    pub(super) fn watches(&self, manual: bool, empty: bool) -> Vec<Stamp> {
        let mut deps = self.dependencies.clone();
        if !manual {
            deps.extend(self.directories.iter().filter(|d| empty || d.path.components().any(|p| matches!(p.as_os_str().to_str(), Some("res" | "icons" | "assets" | "resources" | "public")))).cloned());
        }
        deps
    }

    pub(super) fn missing_layer(&mut self, base: &Path) {
        if self.missing.len() < 96 {
            for ext in ["xml", "png", "webp"] {
                let path = base.with_extension(ext);
                if allowed(&path) {
                    self.missing.push(path)
                }
            }
        }
    }

    pub(super) fn watch_unavailable(&mut self, saved: &Saved) -> Vec<Stamp> {
        let mut watch = self.watches(false, true);
        for path in &self.missing {
            if !watch.iter().any(|s| s.path == *path) {
                watch.push(Stamp { path: path.clone(), size: u64::MAX, modified: 0 });
            }
        }
        for dep in &saved.dependencies {
            if !watch.iter().any(|s| s.path == dep.path) && watch.len() < 640 {
                watch.push(self.current(&dep.path));
            }
        }
        watch
    }

    pub(super) fn declaration_changed(&self, saved: &Saved) -> bool {
        self.dependencies.iter().any(|s| {
            let path = &s.path;
            (path.ends_with("AndroidManifest.xml") || path.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e, "toml" | "webmanifest" | "html" | "json" | "yaml" | "yml" | "csproj" | "appxmanifest" | "desktop")))
                && saved.dependencies.iter().any(|old| old.path == *path && old != s)
        })
    }

    pub(super) fn changed(&mut self, previous: &[Stamp]) -> bool {
        previous.is_empty() || previous.iter().any(|entry| self.current(&entry.path) != *entry)
    }
}
