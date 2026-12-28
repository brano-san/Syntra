use super::{DecodedImage, Error, Result};
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg,
};
use roxmltree::{Document, Node, ParsingOptions};
use svgtypes::{PathParser, PathSegment};

pub(super) const MAX_XML: usize = 512 * 1024;
const MAX_ELEMENTS: u32 = 8192;
const MAX_COORD: f64 = 131072.;

pub(super) fn document(bytes: &[u8]) -> Result<Document<'_>> {
    if bytes.len() > MAX_XML {
        return Err(Error::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Error::InvalidData)?;
    let options = ParsingOptions { allow_dtd: false, entity_resolver: None, nodes_limit: MAX_ELEMENTS };
    let doc = Document::parse_with_options(text, options).map_err(|_| Error::InvalidData)?;
    if doc.descendants().any(|n| n.ancestors().nth(33).is_some() || n.attributes().len() > 96) {
        return Err(Error::TooLarge);
    }
    if doc.descendants().any(|n| n.tag_name().name().eq_ignore_ascii_case("script") || n.attributes().any(|a| a.name().get(..2).is_some_and(|s| s.eq_ignore_ascii_case("on")))) {
        return Err(Error::Unsupported);
    }
    Ok(doc)
}

pub(super) fn validate_path(data: &str, remaining: &mut usize) -> Result<()> {
    use PathSegment::*;
    let coord = |value: f64| value.abs() <= MAX_COORD;
    let mut closes = 0;
    for segment in PathParser::from(data) {
        let segment = segment.map_err(|_| Error::InvalidData)?;
        closes = if matches!(segment, ClosePath { .. }) { closes + 1 } else { 0 };
        if closes > 8 {
            return Err(Error::TooLarge);
        }
        let cost = if matches!(segment, EllipticalArc { .. }) { 8 } else { 1 };
        *remaining = remaining.checked_sub(cost).ok_or(Error::TooLarge)?;
        let valid = match segment {
            MoveTo { x, y, .. } | LineTo { x, y, .. } | SmoothQuadratic { x, y, .. } => coord(x) && coord(y),
            HorizontalLineTo { x, .. } => coord(x),
            VerticalLineTo { y, .. } => coord(y),
            CurveTo { x1, y1, x2, y2, x, y, .. } => [x1, y1, x2, y2, x, y].into_iter().all(coord),
            SmoothCurveTo { x2, y2, x, y, .. } => [x2, y2, x, y].into_iter().all(coord),
            Quadratic { x1, y1, x, y, .. } => [x1, y1, x, y].into_iter().all(coord),
            EllipticalArc { rx, ry, x_axis_rotation, x, y, .. } => {
                let (a, b) = (rx.abs(), ry.abs());
                [rx, ry, x_axis_rotation, x, y].into_iter().all(coord) && (a.min(b) == 0. || a.max(b) <= a.min(b) * 1024.)
            }
            ClosePath { .. } => true,
        };
        if !valid {
            return Err(Error::TooLarge);
        }
    }
    Ok(())
}

pub(super) fn size(w: f32, h: f32, side: u32) -> Result<(u32, u32)> {
    if !(0.001..=131072.).contains(&w) || !(0.001..=131072.).contains(&h) || !(1..=512).contains(&side) {
        return Err(Error::InvalidData);
    }
    let scale = side as f32 / w.max(h);
    Ok(((w * scale).round().max(1.) as u32, (h * scale).round().max(1.) as u32))
}

pub(super) fn finish(pixmap: Pixmap, original: (u32, u32)) -> Result<DecodedImage> {
    let (width, height) = (pixmap.width(), pixmap.height());
    if !pixmap.pixels().iter().any(|p| p.alpha() > 0) {
        return Err(Error::InvalidData);
    }
    let mut rgba = pixmap.take();
    for p in rgba.as_chunks_mut::<4>().0 {
        let a = u32::from(p[3]);
        if a != 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Ok(DecodedImage { width, height, original, rgba })
}

fn check_css(css: &str) -> Result<()> {
    if css.len() > 8192 || css.contains(['@', '\\']) || css.contains("/*") || css.matches('{').count() > 64 {
        return Err(Error::Unsupported);
    }
    for property in css.split([';', '{', '}']) {
        let Some((key, value)) = property.split_once(':') else { continue };
        let key = key.trim();
        let value = value.trim();
        let local_paint = matches!(key, "fill" | "stroke") && value.strip_prefix("url(#").and_then(|v| v.strip_suffix(')')).is_some_and(|id| !id.contains(['(', ')']));
        if matches!(key, "d" | "filter" | "stroke-dasharray") && value != "none" || value.contains("url(") && !local_paint || value.contains("path(") {
            return Err(Error::Unsupported);
        }
    }
    Ok(())
}

fn count_geometry(node: Node<'_, '_>, budget: &mut usize) -> Result<()> {
    if let Some(data) = node.attribute("d") {
        validate_path(data, budget)?;
    }
    if let Some(points) = node.attribute("points") {
        for pair in svgtypes::PointsParser::from(points) {
            *budget = budget.checked_sub(1).ok_or(Error::TooLarge)?;
            if pair.0.abs() > MAX_COORD || pair.1.abs() > MAX_COORD {
                return Err(Error::TooLarge);
            }
        }
    }
    Ok(())
}

fn inspect(root: Node<'_, '_>) -> Result<()> {
    let mut budget: usize = 16384;
    let mut paths: usize = 1024;
    let mut uses = Vec::new();
    let mut links = 0;
    let mut css_bytes = 16384usize;
    for node in root.descendants().filter(Node::is_element) {
        let tag = node.tag_name().name();
        match tag {
            "filter" | "pattern" | "foreignObject" | "image" | "marker" | "text" => return Err(Error::Unsupported),
            "style" => {
                let css = node.children().filter(Node::is_text).filter_map(|n| n.text()).collect::<String>();
                css_bytes = css_bytes.checked_sub(css.len()).ok_or(Error::TooLarge)?;
                check_css(&css)?;
            }
            "path" | "polyline" | "polygon" => {
                paths = paths.checked_sub(1).ok_or(Error::TooLarge)?;
                count_geometry(node, &mut budget)?;
            }
            "clipPath" | "mask" if node.descendants().any(|n| n.attribute("mask").is_some() || n.attribute("clip-path").is_some() || n.has_tag_name("use")) => return Err(Error::Unsupported),
            _ => {}
        }
        for attr in node.attributes() {
            match attr.name() {
                "href" => {
                    let id = attr.value().strip_prefix('#').ok_or(Error::Unsupported)?;
                    links += 1;
                    match tag {
                        "use" => uses.push(id),
                        "linearGradient" | "radialGradient" => {}
                        _ => return Err(Error::Unsupported),
                    }
                }
                "d" | "mask" | "clip-path" | "points" | "id" if attr.namespace().is_some() => return Err(Error::Unsupported),
                "mask" | "clip-path" => links += 1,
                "stroke-dasharray" | "filter" if attr.value() != "none" => return Err(Error::Unsupported),
                "style" => check_css(attr.value())?,
                _ => {}
            }
            if links > 64 {
                return Err(Error::TooLarge);
            }
        }
    }
    for id in uses {
        let target = root.descendants().find(|n| n.attribute("id") == Some(id)).ok_or(Error::InvalidData)?;
        for child in target.descendants().filter(Node::is_element) {
            if child.has_tag_name("use") || child.attribute("mask").is_some() || child.attribute("clip-path").is_some() {
                return Err(Error::Unsupported);
            }
            budget = budget.checked_sub(1).ok_or(Error::TooLarge)?;
            count_geometry(child, &mut budget)?;
        }
    }
    Ok(())
}

pub(super) fn render(bytes: &[u8], side: u32) -> Result<DecodedImage> {
    let doc = document(bytes)?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg" || !matches!(root.tag_name().namespace(), None | Some("http://www.w3.org/2000/svg")) {
        return Err(Error::Unsupported);
    }
    inspect(root)?;
    let opts = usvg::Options { max_depth: 48, ..Default::default() };
    let resolvers = usvg::Resolvers { image_href: usvg::ImageHrefResolver { resolve_data: Box::new(|_, _, _, _| None), resolve_string: Box::new(|_, _, _| None) } };
    let tree = usvg::Tree::from_xmltree(&doc, &opts, &resolvers).map_err(|_| Error::InvalidData)?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let (width, height) = size(w, h, side)?;
    let mut pixmap = Pixmap::new(width, height).ok_or(Error::InvalidData)?;
    resvg::render(&tree, Transform::from_scale(width as f32 / w, height as f32 / h), &mut pixmap.as_mut());
    finish(pixmap, (w.round().max(1.) as u32, h.round().max(1.) as u32))
}

#[cfg(test)]
mod tests;
