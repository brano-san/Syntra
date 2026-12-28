use super::{Candidate, Files};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

mod android;
mod desktop;
mod web;
#[cfg(test)]
mod tests;

const METADATA: usize = 256 << 10;
const CONFIG: u32 = 8800;
const LAUNCHER: u32 = 5700;
const FALLBACK: u32 = 4100;
const EXTENSIONS: [&str; 8] = ["svg", "ico", "png", "webp", "jpg", "jpeg", "gif", "xml"];

pub(super) fn candidates(files: &mut Files) -> Vec<Candidate> {
    let mut search = Search { files, ranked: BTreeMap::new(), names: BTreeSet::new(), probes: 0, reads: 0 };
    let root = search.files.list(Path::new(""));
    let modules = modules(search.files, &root);
    android::collect(&mut search, &modules);
    desktop::collect(&mut search, &root, &modules);
    web::collect(&mut search, &root);
    search.conventional(&root);
    let mut ranked: Vec<_> = search.ranked.into_iter().map(|(path, (score, layers))| Candidate { path, score, layers }).collect();
    ranked.sort_by_key(|item| std::cmp::Reverse(item.score));
    ranked.truncate(64);
    ranked
}

fn name(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or_default()
}

fn extension(path: &Path) -> &str {
    path.extension().and_then(|n| n.to_str()).unwrap_or_default()
}

fn recognized(path: &Path) -> bool {
    EXTENSIONS.iter().any(|e| extension(path).eq_ignore_ascii_case(e))
}

fn ignored(path: &Path) -> bool {
    let leaf = name(path).to_ascii_lowercase();
    leaf.starts_with('.')
        || matches!(
            leaf.as_str(),
            "node_modules"
                | "target"
                | "build"
                | "dist"
                | "vendor"
                | "out"
                | "bin"
                | "obj"
                | "docs"
                | "doc"
                | "examples"
                | "example"
                | "samples"
                | "sample"
                | "test"
                | "tests"
                | "fixtures"
                | "third_party"
                | "third-party"
                | "dependencies"
                | "deps"
                | "external"
                | "generated"
                | "packages-cache"
                | "pods"
                | "coverage"
                | "screenshots"
                | "assets"
                | "icons"
                | "resources"
                | "public"
        )
        || leaf.ends_with(".tests")
}

fn modules(files: &mut Files, root: &[PathBuf]) -> Vec<PathBuf> {
    let mut modules = vec![];
    for dir in root.iter().filter(|p| !ignored(p)).take(80) {
        if files.is_dir(dir) {
            modules.push(dir.to_owned());
            if matches!(name(dir), "android" | "apps" | "modules" | "src" | "packages") {
                modules.extend(files.list(dir).into_iter().filter(|p| !ignored(p) && files.is_dir(p)).take(12));
            }
        }
    }
    modules.sort_by(|a, b| {
        let rank = |p: &Path| match name(p) {
            "app" | "App" => 0,
            "android" | "src" | "desktop" | "mobile" => 1,
            _ => 2,
        };
        rank(a).cmp(&rank(b)).then(a.cmp(b))
    });
    modules.dedup();
    modules.truncate(24);
    modules
}

fn relative(base: &Path, value: &str) -> Option<PathBuf> {
    let value = value.trim();
    if value.is_empty() || value.len() > 512 || value.contains([':', '\0', '$', '*', '?', '<', '>', '|']) || value.starts_with(['/', '\\']) {
        return None;
    }
    let mut path = base.to_owned();
    for part in value.split(['/', '\\']) {
        match part {
            "." | "" => {}
            ".." => {
                path.pop().then_some(())?;
            }
            _ if part.ends_with([' ', '.']) || part.contains(char::is_control) => return None,
            _ => path.push(part),
        }
    }
    (path.components().count() <= 16).then_some(path)
}

fn xml(input: &str) -> Option<roxmltree::Document<'_>> {
    let opts = roxmltree::ParsingOptions { allow_dtd: false, nodes_limit: 8192, ..Default::default() };
    roxmltree::Document::parse_with_options(input, opts).ok()
}

type Score = (u32, Option<(String, String)>);

struct Search<'a> {
    files: &'a mut Files,
    ranked: BTreeMap<PathBuf, Score>,
    names: BTreeSet<String>,
    probes: usize,
    reads: usize,
}

impl Search<'_> {
    fn text(&mut self, path: &Path) -> Option<String> {
        if self.reads >= 88 || !self.files.exists(path) {
            return None;
        }
        self.reads += 1;
        let mut bytes = self.files.read(path, METADATA).ok()?;
        if bytes.starts_with(b"\xef\xbb\xbf") {
            bytes.drain(..3);
        }
        String::from_utf8(bytes).ok()
    }

    fn add(&mut self, path: PathBuf, score: u32) {
        if !recognized(&path) || self.probes >= 512 {
            return;
        }
        self.probes += 1;
        if self.files.exists(&path) && !self.files.is_dir(&path) {
            let priority = match extension(&path).to_ascii_lowercase().as_str() {
                "svg" | "xml" => 25,
                "ico" => 8,
                _ => 0,
            };
            let entry = self.ranked.entry(path).or_default();
            entry.0 = entry.0.max(score + priority);
        }
    }

    fn explicit(&mut self, base: &Path, value: &str, score: u32) {
        if let Some(path) = relative(base, value) {
            if path.extension().is_none() {
                for ext in ["ico", "png", "svg", "webp"] {
                    self.add(path.with_extension(ext), score);
                }
            } else {
                self.add(path, score);
            }
        }
    }

    fn conventional(&mut self, root: &[PathBuf]) {
        self.resources(root, FALLBACK);
        if root.is_empty() {
            self.explicit(Path::new(""), "favicon", LAUNCHER);
            self.explicit(Path::new(""), "icon", FALLBACK);
        }
        for dir in ["assets", "assets/icons", "assets/icon", "assets/images", "resources", "resources/icons", "icons", "icon", "res", "resources/AppIcon"] {
            let (top, sub) = dir.split_once('/').unwrap_or((dir, ""));
            if root.is_empty() {
                self.asset_dir(Path::new(dir), FALLBACK);
            } else {
                for actual in root.iter().filter(|p| name(p).eq_ignore_ascii_case(top)) {
                    if sub.is_empty() {
                        self.asset_dir(actual, FALLBACK);
                    } else {
                        self.asset_dir(&actual.join(sub), FALLBACK);
                    }
                }
            }
        }
    }

    fn asset_dir(&mut self, dir: &Path, score: u32) {
        if self.files.is_dir(dir) {
            let entries = self.files.list(dir);
            if entries.is_empty() {
                self.explicit(dir, "icon", score);
            }
            self.resources(&entries, score);
        }
    }

    fn resources(&mut self, entries: &[PathBuf], score: u32) {
        for entry in entries.iter().filter(|p| recognized(p)) {
            let stem = entry.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_ascii_lowercase();
            let size = stem.strip_prefix("icon-").or_else(|| stem.strip_prefix("app-icon-")).unwrap_or(&stem);
            let resize = size.split_once('x').is_some_and(|(x, y)| x == y.trim_end_matches("@2x") && x.parse::<u16>().is_ok_and(|n| n >= 16)) || size.len() < stem.len() && size.parse::<u16>().is_ok_and(|n| n >= 16);
            let folder = entry.parent().map(name).unwrap_or_default();
            let priority = if self.names.contains(&stem) {
                score.max(LAUNCHER + 150)
            } else if matches!(stem.as_str(), "appicon" | "app-icon" | "app_icon" | "applicationicon" | "launcher_icon" | "launcher-icon" | "ic_launcher" | "icon" | "application" | "windows-icon" | "app" | "square150x150logo" | "square44x44logo") {
                score + 200
            } else if matches!(folder, "icon" | "icons" | "AppIcon") && (resize || stem == "logo") {
                score
            } else {
                continue;
            };
            self.add(entry.clone(), priority);
        }
    }
}
