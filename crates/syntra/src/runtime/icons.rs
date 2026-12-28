use super::ports::{Error, Result, WorkPort, Write};
use super::{work, Cancellation, Effect, ProjectId, Target, TargetPath, Update};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use syntra_core::phrase;
use syntra_ui::effect::{DecodedImage, IconChoice, IconInfo, IconState};

mod files;
mod android;
mod svg;
mod discovery;
mod monitor;
#[cfg(test)]
mod tests;

pub(super) use monitor::Monitor;
use files::{Files, Stamp};

const SIDE: u32 = 256;
const MAX_ICON: usize = 64 << 20;

struct Candidate {
    path: PathBuf,
    score: u32,
    layers: Option<(String, String)>,
}

struct Rendered {
    icon: DecodedImage,
    info: IconInfo,
    layers: Option<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Saved {
    info: Option<IconInfo>,
    dependencies: Vec<Stamp>,
    #[serde(skip)]
    retry: Option<Vec<Stamp>>,
    layers: Option<(String, String)>,
    external: bool,
}

fn normalize(mut icon: DecodedImage) -> Result<DecodedImage> {
    let (w, h) = (icon.width, icon.height);
    let (mut l, mut t, mut r, mut b) = (w, h, 0, 0);
    for (i, pixel) in icon.rgba.as_chunks::<4>().0.iter().enumerate() {
        if pixel[3] == 0 {
            continue;
        }
        let (x, y) = (i as u32 % w, i as u32 / w);
        l = l.min(x);
        t = t.min(y);
        r = r.max(x + 1);
        b = b.max(y + 1);
    }
    if r <= l || b <= t {
        return Err(Error::InvalidData);
    }
    let extent = (r - l).max(b - t);
    if extent * 100 >= w.max(h) * 72 || extent < 3 {
        return Ok(icon);
    }
    let side = (extent * 100).div_ceil(84);
    let ox = (side - (r - l)) / 2;
    let oy = (side - (b - t)) / 2;
    let mut rgba = vec![0; (side * side * 4) as usize];
    for y in t..b {
        let start = (((oy + y - t) * side + ox) * 4) as usize;
        rgba[start..start + ((r - l) * 4) as usize].copy_from_slice(&icon.rgba[((y * w + l) * 4) as usize..((y * w + r) * 4) as usize]);
    }
    icon.width = side;
    icon.height = side;
    icon.rgba = rgba;
    Ok(icon)
}

fn decode(files: &mut Files, path: &Path, bytes: &[u8]) -> Result<(DecodedImage, &'static str)> {
    let kind = if bytes.starts_with(b"\x89PNG") {
        "PNG"
    } else if bytes.starts_with(b"\xff\xd8") {
        "JPEG"
    } else if bytes.starts_with(b"GIF") {
        "GIF"
    } else if bytes.starts_with(b"RIFF") {
        "WebP"
    } else {
        "ICO"
    };
    let trimmed = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes).trim_ascii_start();
    if trimmed.starts_with(b"<") {
        let doc = svg::document(trimmed)?;
        match doc.root_element().tag_name().name() {
            "vector" => return Ok((normalize(android::render(files, path, trimmed, SIDE * 2)?)?, "VectorDrawable")),
            "adaptive-icon" => return Ok((android::render(files, path, trimmed, SIDE)?, "AdaptiveIcon")),
            "svg" if path.extension().is_some_and(|s| s.eq_ignore_ascii_case("svg") || s.eq_ignore_ascii_case("xml")) => return Ok((svg::render(trimmed, SIDE)?, "SVG")),
            _ => return Err(Error::Unsupported),
        }
    }
    let mut icon = super::image::icon(bytes)?;
    if path.file_stem().is_some_and(|s| s.to_string_lossy().to_ascii_lowercase().ends_with("foreground")) {
        icon = normalize(icon)?
    }
    Ok((icon, kind))
}

fn byte_limit(path: &Path) -> usize {
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("xml") || ext.eq_ignore_ascii_case("svg")) {
        svg::MAX_XML
    } else {
        MAX_ICON
    }
}

fn icon_error(path: &Path, error: Error) -> Error {
    match error {
        Error::TooLarge if byte_limit(path) == svg::MAX_XML => Error::Service(phrase!("The XML icon exceeds 512 KiB or is too complex.", "Значок XML больше 512 КиБ или содержит слишком сложную графику.").into()),
        _ => error,
    }
}

impl Candidate {
    fn load(&self, files: &mut Files, manual: bool) -> Result<Rendered> {
        let (icon, format) = if let Some((fg, bg)) = &self.layers {
            (android::compose(files, &self.path, fg, bg, SIDE)?, "AdaptiveIcon")
        } else {
            let bytes = files.read(&self.path, byte_limit(&self.path)).map_err(|e| icon_error(&self.path, e))?;
            decode(files, &self.path, &bytes).map_err(|e| icon_error(&self.path, e))?
        };
        rendered(icon, format, &self.path, self.layers.clone(), manual)
    }
}

fn rendered(mut icon: DecodedImage, format: &str, path: &Path, layers: Option<(String, String)>, manual: bool) -> Result<Rendered> {
    if !icon.rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0) {
        return Err(Error::InvalidData);
    }
    if icon.width.max(icon.height) > SIDE {
        let original = icon.original;
        let size = (icon.width, icon.height);
        icon = super::image::finish(icon.rgba, size, size, SIDE)?;
        icon.original = original;
    }
    let path = path.to_str().ok_or(Error::InvalidData)?.replace('\\', "/");
    let info = IconInfo { manual, path, format: format.to_owned(), original: icon.original };
    Ok(Rendered { icon, info, layers })
}

fn quality(r: &Rendered) -> u32 {
    let (w, h) = r.icon.original;
    let aspect = w.min(h).saturating_mul(35) / w.max(h).max(1);
    let resolution = if matches!(r.info.format.as_str(), "SVG" | "VectorDrawable" | "AdaptiveIcon") { 48 } else { w.min(h).min(512) * 45 / 512 };
    let alpha = r.icon.rgba.as_chunks::<4>().0.iter().any(|p| p[3] < 240);
    aspect + resolution + u32::from(alpha) * 8
}

fn ranked(files: &mut Files, all: bool) -> Vec<Rendered> {
    let candidates = discovery::candidates(files);
    let mut found = Vec::new();
    let mut best = 0;
    for candidate in candidates.into_iter().take(24) {
        if !all && best > candidate.score + 99 {
            break;
        }
        if let Ok(rendered) = candidate.load(files, false) {
            let score = candidate.score + quality(&rendered);
            best = best.max(score);
            found.push((score, rendered));
        }
    }
    found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    found.into_iter().map(|(_, r)| r).collect()
}

fn gallery(files: &mut Files) -> Vec<IconChoice> {
    let mut hashes = std::collections::HashSet::new();
    ranked(files, true)
        .into_iter()
        .filter_map(|r| {
            use sha2::Digest;
            let (w, h) = (r.icon.width, r.icon.height);
            if !hashes.insert((w, h, sha2::Sha256::digest(&r.icon.rgba))) {
                return None;
            }
            let preview = super::image::finish(r.icon.rgba, (w, h), (w, h), 96).ok()?;
            Some(IconChoice { info: r.info, preview })
        })
        .collect()
}

pub(super) struct Task {
    root: Option<PathBuf>,
    cached: Option<Arc<Saved>>,
    has_icon: bool,
    pub(super) automatic: bool,
    settled: bool,
}

pub(super) struct Outcome {
    saved: Arc<Saved>,
    write: Option<Write>,
    changed: bool,
    notify: bool,
}

fn external(port: &dyn WorkPort, source: &TargetPath, c: &Cancellation) -> Result<Rendered> {
    let path = Path::new(source.path.as_ref());
    let name = Path::new(path.file_name().ok_or(Error::InvalidData)?);
    let parent = path.parent().ok_or(Error::InvalidData)?;
    let res = parent.parent().filter(|dir| source.target.is_local() && dir.file_name().is_some_and(|s| s == "res") && parent.file_name().is_some_and(|s| matches!(s.to_string_lossy().split('-').next(), Some("drawable" | "mipmap"))));
    let mut files = if let Some(root) = res { Files::new(root)?.with_cancel(c) } else { Files::isolated() };
    let relative = res.and_then(|r| path.strip_prefix(r).ok()).unwrap_or(name);
    let bytes = if source.target.is_local() { Files::new(parent)?.with_cancel(c).read(name, byte_limit(path)) } else { work::read_source(port, source, &source.path, None, i64::MAX, c) }.map_err(|e| icon_error(path, e))?;
    let (icon, format) = decode(&mut files, relative, &bytes).map_err(|e| icon_error(path, e))?;
    rendered(icon, format, name, None, true)
}

fn unavailable() -> Error {
    Error::Service(phrase!("The original project icon is unavailable. Select the file again.", "Исходный значок проекта недоступен. Выберите файл заново.").into())
}

fn refresh(files: &mut Files, previous: Option<&Saved>, automatic: bool, has_icon: bool) -> Result<Option<Rendered>> {
    let prior = previous.and_then(|s| s.info.as_ref().map(|info| (s, info)));
    let original = |saved: &Saved, info: &IconInfo| Candidate { path: info.path.clone().into(), score: 0, layers: saved.layers.clone() };
    if let Some((saved, info)) = prior.filter(|(_, i)| i.manual) {
        return original(saved, info).load(files, true).map(Some);
    }
    let selected = ranked(files, false).into_iter().next();
    if has_icon && selected.is_none() {
        return Err(unavailable());
    }
    if let Some((saved, info)) = prior {
        if automatic && selected.as_ref().is_some_and(|s| s.info.path != info.path || s.layers != saved.layers) && !files.declaration_changed(saved) && original(saved, info).load(files, false).is_err() {
            return Err(unavailable());
        }
    }
    Ok(selected)
}

impl Task {
    pub(super) fn choices(&self, c: &Cancellation) -> Vec<IconChoice> {
        self.root.as_deref().and_then(|root| Files::new(root).ok()).map(|files| gallery(&mut files.with_cancel(c))).unwrap_or_default()
    }

    pub(super) fn run(self, project: ProjectId, effect: Effect, targets: &[Target], port: &dyn WorkPort, c: &Cancellation) -> Result<Outcome> {
        let mut files = self.root.as_deref().map(Files::new).transpose()?.map(|f| f.with_cancel(c));
        let mut cache = self.cached;
        let startup = cache.is_none();
        if self.has_icon && startup && matches!(effect, Effect::RefreshIcon(_)) {
            let store = port.image_store()?;
            let source = store.icon_source(project)?.wait()?;
            let saved = source.as_deref().filter(|v| v.len() <= 128 << 10).and_then(|v| serde_json::from_slice::<Saved>(v).ok());
            cache = Some(Arc::new(saved.unwrap_or(Saved { retry: None, info: None, dependencies: vec![], layers: None, external: true })));
        }
        let mut outside = false;
        let selected = match effect {
            Effect::SetProjectIcon { source: Some(path), .. } => {
                let source = work::picked(targets, Target::Local, path.to_str().ok_or(Error::InvalidData)?)?;
                let local = self.root.as_ref().and_then(|root| path.strip_prefix(root).ok()).filter(|_| source.target.is_local());
                if let (Some(path), Some(files)) = (local, files.as_mut()) {
                    Some(Candidate { path: path.to_owned(), score: 0, layers: None }.load(files, true)?)
                } else {
                    outside = true;
                    Some(external(port, &source, c)?)
                }
            }
            Effect::ChooseIcon { path, .. } => {
                let files = files.as_mut().ok_or_else(unavailable)?;
                let candidate = discovery::candidates(files).into_iter().find(|item| item.path == Path::new(&path)).ok_or_else(unavailable)?;
                files.dependencies.clear();
                Some(candidate.load(files, true)?)
            }
            Effect::SetProjectIcon { source: None, .. } => files.as_mut().and_then(|files| ranked(files, false).into_iter().next()),
            Effect::RefreshIcon(_) => {
                if let Some(saved) = cache.as_ref() {
                    if saved.external {
                        if !self.automatic {
                            return Err(unavailable());
                        }
                        return Ok(Outcome { saved: saved.clone(), write: None, changed: false, notify: startup });
                    }
                    if self.automatic && !self.settled {
                        let changed = files.as_mut().is_some_and(|files| files.changed(saved.retry.as_deref().unwrap_or(&saved.dependencies)));
                        return Ok(Outcome { saved: saved.clone(), write: None, changed, notify: startup });
                    }
                }
                let files = files.as_mut().ok_or_else(unavailable)?;
                match refresh(files, cache.as_deref(), self.automatic, self.has_icon) {
                    Ok(selected) => selected,
                    Err(_) if self.automatic && cache.is_some() => {
                        c.check()?;
                        let mut saved = cache.ok_or_else(unavailable)?;
                        let watch = files.watch_unavailable(&saved);
                        Arc::make_mut(&mut saved).retry = Some(watch);
                        return Ok(Outcome { saved, write: None, changed: false, notify: false });
                    }
                    Err(e) => return Err(e),
                }
            }
            _ => return Err(Error::InvalidData),
        };
        c.check()?;
        let info = selected.as_ref().map(|r| r.info.clone());
        let layers = selected.as_ref().and_then(|r| r.layers.clone());
        let dependencies = files.map(|f| f.watches(info.as_ref().is_some_and(|i| i.manual), info.is_none())).unwrap_or_default();
        let saved = Arc::new(Saved { retry: None, info: info.clone(), dependencies, layers, external: outside });
        let write = if let Some(r) = selected {
            let original = Some(super::image::encode_png(&r.icon)?);
            let source = serde_json::to_vec(saved.as_ref()).map_err(|_| Error::InvalidData)?;
            if source.len() > 128 << 10 {
                return Err(Error::TooLarge);
            }
            let icon = syntra_ui::prepare_icon(r.icon);
            Some(Write::Icon { project, original, source: Some(source), icon, info })
        } else if self.has_icon || !self.automatic {
            Some(Write::Icon { project, original: None, source: None, icon: IconState::None, info: None })
        } else {
            None
        };
        Ok(Outcome { saved, write, changed: false, notify: false })
    }
}
