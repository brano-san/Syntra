use super::{svg, DecodedImage, Error, Files, Result};
use resvg::tiny_skia::{Color, ColorU8, FillRule, FilterQuality, Mask, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Shader, Transform};
use roxmltree::Node;
use std::path::{Path, PathBuf};

mod colors;
mod resources;
mod vector;
#[cfg(test)]
mod tests;

use resources::Resources;
use colors::literal;

const ANDROID: &str = "http://schemas.android.com/apk/res/android";
type Xml<'a> = Node<'a, 'a>;
type Size = (u32, u32);

pub(super) fn candidates(files: &mut Files, res: &Path, references: &[&str]) -> Vec<(Vec<PathBuf>, bool)> {
    let mut resources = Resources::new(files, res);
    resources.values_limit = 8;
    references
        .iter()
        .map(|name| {
            resources
                .resolve(name)
                .map(|(resolved, files)| {
                    let valid = !files.is_empty() || literal(&resolved).is_ok();
                    (files, valid)
                })
                .unwrap_or_default()
        })
        .collect()
}

pub(super) fn render(files: &mut Files, path: &Path, bytes: &[u8], side: u32) -> Result<DecodedImage> {
    let doc = svg::document(bytes)?;
    let root = doc.root_element();
    if root.tag_name().namespace().is_some() {
        return Err(Error::Unsupported);
    }
    let mut renderer = Renderer::new(files, &resources::root(path));
    renderer.stack.push(path.to_owned());
    if root.has_tag_name("adaptive-icon") {
        let layer = |name| root.children().find(|node| node.has_tag_name(name)).ok_or(Error::InvalidData);
        let background = layer("background")?;
        let foreground = layer("foreground")?;
        let icon = renderer.adaptive(side, |r, size, front| r.child(if front { foreground } else { background }, size))?;
        return svg::finish(icon, (108, 108));
    }
    if !root.has_tag_name("vector") {
        return Err(Error::Unsupported);
    }
    let w = dimension(root, "width", number(root, "viewportWidth", 0.)?)?;
    let h = dimension(root, "height", number(root, "viewportHeight", 0.)?)?;
    let size = svg::size(w, h, side)?;
    let icon = renderer.vector(root, size, false)?;
    svg::finish(icon, (w.round().max(1.) as u32, h.round().max(1.) as u32))
}

pub(super) fn compose(files: &mut Files, res: &Path, foreground: &str, background: &str, side: u32) -> Result<DecodedImage> {
    let mut renderer = Renderer::new(files, res);
    let icon = renderer.adaptive(side, |r, size, front| r.drawable(if front { foreground } else { background }, size))?;
    svg::finish(icon, (108, 108))
}

struct Renderer<'a> {
    resources: Resources<'a>,
    stack: Vec<PathBuf>,
    reads: usize,
    bytes: usize,
    pixels: u64,
    paths: usize,
    segments: usize,
    depth: u8,
}

impl<'a> Renderer<'a> {
    fn new(files: &'a mut Files, res: &Path) -> Self {
        Self { resources: Resources::new(files, res), stack: Vec::new(), reads: 48, bytes: 32 << 20, pixels: 6 << 20, paths: 1024, segments: 16384, depth: 0 }
    }

    fn pixmap(&mut self, (width, height): Size) -> Result<Pixmap> {
        self.pixels = self.pixels.checked_sub(u64::from(width) * u64::from(height)).ok_or(Error::TooLarge)?;
        Pixmap::new(width, height).ok_or(Error::InvalidData)
    }

    fn reference<T>(&mut self, value: &str, solid: impl Fn(&mut Self, Color) -> Result<T>, render: impl Fn(&mut Self, &Path, &[u8]) -> Result<T>) -> Result<T> {
        if self.stack.len() >= 12 {
            return Err(Error::TooLarge);
        }
        let (resolved, paths) = self.resources.resolve(value)?;
        if paths.is_empty() {
            return solid(self, literal(&resolved)?);
        }
        let mut failure = Error::InvalidData;
        for path in paths.into_iter().take(6) {
            if self.stack.contains(&path) {
                continue;
            }
            self.reads = self.reads.checked_sub(1).ok_or(Error::TooLarge)?;
            let maximum = if path.extension().is_some_and(|s| s == "xml") { svg::MAX_XML } else { 16 << 20 };
            let Ok(bytes) = self.resources.files.read(&path, self.bytes.min(maximum)) else { continue };
            self.bytes = self.bytes.checked_sub(bytes.len()).ok_or(Error::TooLarge)?;
            self.stack.push(path.clone());
            let result = render(self, &path, &bytes);
            self.stack.pop();
            match result {
                Ok(data) => return Ok(data),
                Err(error) => failure = error,
            }
        }
        Err(failure)
    }

    fn solid(&mut self, color: Color, size: Size) -> Result<Pixmap> {
        let mut icon = self.pixmap(size)?;
        icon.fill(color);
        Ok(icon)
    }

    fn drawable(&mut self, value: &str, size: Size) -> Result<Pixmap> {
        self.reference(
            value,
            |r, color| r.solid(color, size),
            |r, path, bytes| {
                if path.extension().is_some_and(|ext| ext == "xml") {
                    let doc = svg::document(bytes)?;
                    return r.draw(doc.root_element(), size);
                }
                let image = super::super::image::decode(bytes, size.0.max(size.1))?;
                let mut bitmap = r.pixmap((image.width, image.height))?;
                for (p, s) in bitmap.pixels_mut().iter_mut().zip(image.rgba.as_chunks::<4>().0) {
                    *p = ColorU8::from_rgba(s[0], s[1], s[2], s[3]).premultiply();
                }
                if (image.width, image.height) == size {
                    return Ok(bitmap);
                }
                let mut result = r.pixmap(size)?;
                let scale = Transform::from_scale(size.0 as f32 / image.width as f32, size.1 as f32 / image.height as f32);
                let paint = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
                result.draw_pixmap(0, 0, bitmap.as_ref(), &paint, scale, None);
                Ok(result)
            },
        )
    }

    fn draw(&mut self, node: Xml<'_>, size: Size) -> Result<Pixmap> {
        if self.depth >= 16 {
            return Err(Error::TooLarge);
        }
        self.depth += 1;
        let result = self.layer(node, size);
        self.depth -= 1;
        result
    }

    fn layer(&mut self, node: Xml<'_>, size: Size) -> Result<Pixmap> {
        match node.tag_name().name() {
            "vector" => self.vector(node, size, false),
            "shape" => self.shape(node, size),
            "color" | "solid" => {
                let ink = self.color(attr(node, "color").or_else(|| node.text()).ok_or(Error::InvalidData)?)?;
                self.solid(ink, size)
            }
            "bitmap" => self.drawable(required(node, "src")?, size),
            "selector" => self.child(default_item(node)?, size),
            "inset" => self.inset(node, size),
            "layer-list" => {
                let mut layer = self.pixmap(size)?;
                for item in node.children().filter(|n| n.has_tag_name("item")) {
                    let child = self.inset(item, size)?;
                    overlay(&mut layer, &child, 0, 0);
                }
                Ok(layer)
            }
            _ => Err(Error::Unsupported),
        }
    }

    fn child(&mut self, node: Xml<'_>, size: Size) -> Result<Pixmap> {
        if let Some(value) = attr(node, "drawable").or_else(|| attr(node, "color")) {
            self.drawable(value, size)
        } else {
            self.draw(node.children().find(Node::is_element).ok_or(Error::InvalidData)?, size)
        }
    }

    fn inset(&mut self, node: Xml<'_>, (w, h): Size) -> Result<Pixmap> {
        let inset = node.has_tag_name("inset");
        let edge = |side, axis: u32| -> Result<u32> {
            let raw = attr(node, side).or_else(|| attr(node, "inset")).unwrap_or("0");
            let ratio = if let Some(value) = raw.strip_suffix('%') { parse(value)? / 100. } else { units(raw)? / 108. };
            if !(0. ..1.).contains(&ratio) {
                return Err(Error::InvalidData);
            }
            Ok((ratio * axis as f32).round() as u32)
        };
        let l = edge(if inset { "insetLeft" } else { "left" }, w)?;
        let r = edge(if inset { "insetRight" } else { "right" }, w)?;
        let t = edge(if inset { "insetTop" } else { "top" }, h)?;
        let b = edge(if inset { "insetBottom" } else { "bottom" }, h)?;
        if l + r >= w || t + b >= h {
            return Err(Error::InvalidData);
        }
        let layer = self.child(node, (w - l - r, h - t - b))?;
        if l + r + t + b == 0 {
            return Ok(layer);
        }
        let mut target = self.pixmap((w, h))?;
        overlay(&mut target, &layer, l as i32, t as i32);
        Ok(target)
    }

    fn shape(&mut self, node: Xml<'_>, size: Size) -> Result<Pixmap> {
        let mut target = self.pixmap(size)?;
        let child = node.children().find(|n| matches!(n.tag_name().name(), "solid" | "gradient")).ok_or(Error::InvalidData)?;
        let shader = if child.has_tag_name("gradient") { self.gradient(child, true)? } else { Shader::SolidColor(self.color(required(child, "color")?)?) };
        let paint = Paint { shader, ..Default::default() };
        let rect = Rect::from_xywh(0., 0., 108., 108.).ok_or(Error::InvalidData)?;
        let path = match attr(node, "shape").unwrap_or("rectangle") {
            "oval" => PathBuilder::from_oval(rect).ok_or(Error::InvalidData)?,
            "rectangle" => {
                let radius = node.children().find(|n| n.has_tag_name("corners")).map(|n| dimension(n, "radius", 0.)).transpose()?.unwrap_or(0.);
                rounded(108., radius)?
            }
            _ => return Err(Error::Unsupported),
        };
        target.fill_path(&path, &paint, FillRule::Winding, Transform::from_scale(size.0 as f32 / 108., size.1 as f32 / 108.), None);
        Ok(target)
    }

    fn adaptive(&mut self, side: u32, mut layer: impl FnMut(&mut Self, Size, bool) -> Result<Pixmap>) -> Result<Pixmap> {
        let mut icon = self.pixmap(svg::size(108., 108., side)?)?;
        let extent = (side * 3).div_ceil(2);
        let offset = -((extent - side) as i32) / 2;
        for front in [false, true] {
            let picture = layer(self, (extent, extent), front)?;
            if front && !picture.pixels().iter().any(|pixel| pixel.alpha() > 0) {
                return Err(Error::InvalidData);
            }
            overlay(&mut icon, &picture, offset, offset);
        }
        let mut mask = Mask::new(side, side).ok_or(Error::InvalidData)?;
        let outline = rounded(side as f32, side as f32 * 0.225)?;
        mask.fill_path(&outline, FillRule::Winding, true, Transform::identity());
        icon.apply_mask(&mask);
        Ok(icon)
    }
}

fn overlay(icon: &mut Pixmap, source: &Pixmap, x: i32, y: i32) {
    icon.draw_pixmap(x, y, source.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
}

fn rounded(side: f32, radius: f32) -> Result<resvg::tiny_skia::Path> {
    let r = radius.clamp(0., side * 0.5);
    let c = r * (1. - 0.5522848);
    let mut path = PathBuilder::new();
    path.move_to(r, 0.);
    path.line_to(side - r, 0.);
    path.cubic_to(side - c, 0., side, c, side, r);
    path.line_to(side, side - r);
    path.cubic_to(side, side - c, side - c, side, side - r, side);
    path.line_to(r, side);
    path.cubic_to(c, side, 0., side - c, 0., side - r);
    path.line_to(0., r);
    path.cubic_to(0., c, c, 0., r, 0.);
    path.close();
    path.finish().ok_or(Error::InvalidData)
}

fn default_item(node: Xml<'_>) -> Result<Xml<'_>> {
    let items = node.children().filter(|n| n.has_tag_name("item"));
    items.clone().find(|n| !n.attributes().any(|a| a.name().starts_with("state_"))).or_else(|| items.into_iter().next()).ok_or(Error::InvalidData)
}

fn attr<'a>(node: Xml<'a>, key: &str) -> Option<&'a str> {
    node.attribute((ANDROID, key)).or_else(|| node.attribute(key)).map(str::trim)
}

fn required<'a>(node: Xml<'a>, key: &str) -> Result<&'a str> {
    attr(node, key).ok_or(Error::InvalidData)
}

fn parse(value: &str) -> Result<f32> {
    value.parse::<f32>().ok().filter(|x| x.abs() <= 131072.).ok_or(Error::InvalidData)
}

fn units(value: &str) -> Result<f32> {
    let raw = ["dp", "dip", "sp", "px", "pt", "mm", "in"].into_iter().find_map(|s| value.strip_suffix(s)).unwrap_or(value);
    parse(raw.trim())
}

fn number(node: Xml<'_>, key: &str, default: f32) -> Result<f32> {
    attr(node, key).map(parse).transpose().map(|v| v.unwrap_or(default))
}

fn dimension(node: Xml<'_>, key: &str, default: f32) -> Result<f32> {
    attr(node, key).map(units).transpose().map(|v| v.unwrap_or(default))
}
