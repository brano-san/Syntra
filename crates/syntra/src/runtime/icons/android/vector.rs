use super::*;
use kurbo::{BezPath, ParamCurve, ParamCurveArclen, PathEl, PathSeg};
use resvg::tiny_skia::{LineCap, LineJoin, Stroke};
use svgtypes::{SimplePathSegment, SimplifyingPathParser};

impl Renderer<'_> {
    pub(super) fn vector(&mut self, node: Xml<'_>, size: Size, rtl: bool) -> Result<Pixmap> {
        let width = number(node, "viewportWidth", 0.)?;
        let height = number(node, "viewportHeight", 0.)?;
        if width < 0.001 || height < 0.001 {
            return Err(Error::InvalidData);
        }
        let mirrored = match attr(node, "autoMirrored") {
            Some("true") => rtl,
            Some("false") | None => false,
            _ => return Err(Error::InvalidData),
        };
        let mut matrix = Transform::from_scale(size.0 as f32 / width, size.1 as f32 / height);
        if mirrored {
            matrix = matrix.pre_translate(width, 0.).pre_scale(-1., 1.);
        }
        let mut target = self.pixmap(size)?;
        self.group(node, &mut target, matrix, None)?;
        let alpha = number(node, "alpha", 1.)?.clamp(0., 1.);
        let tint = attr(node, "tint").filter(|s| *s != "@null").map(|v| self.color(v)).transpose()?.map(|c| c.to_color_u8());
        if alpha != 1. || tint.is_some() {
            for p in target.pixels_mut() {
                let c = tint.unwrap_or_else(|| p.demultiply());
                let opacity = if tint.is_some() { p.alpha() as f32 / 255. } else { 1. };
                *p = ColorU8::from_rgba(c.red(), c.green(), c.blue(), (c.alpha() as f32 * alpha * opacity).round() as u8).premultiply();
            }
        }
        Ok(target)
    }

    fn group(&mut self, node: Xml<'_>, target: &mut Pixmap, matrix: Transform, inherited: Option<&Mask>) -> Result<()> {
        if !matrix.is_valid() || matrix.get_scale().0.max(matrix.get_scale().1) > 65536. {
            return Err(Error::InvalidData);
        }
        let mut local: Option<Mask> = None;
        for child in node.children().filter(Node::is_element) {
            let tag = child.tag_name().name();
            let mask = local.as_ref().or(inherited);
            if tag == "group" {
                let x = number(child, "pivotX", 0.)?;
                let y = number(child, "pivotY", 0.)?;
                let sx = number(child, "scaleX", 1.)?;
                let sy = number(child, "scaleY", 1.)?;
                if sx == 0. || sy == 0. {
                    continue;
                }
                let transform = matrix.pre_translate(x + number(child, "translateX", 0.)?, y + number(child, "translateY", 0.)?).pre_rotate(number(child, "rotation", 0.)?).pre_scale(sx, sy).pre_translate(-x, -y);
                self.group(child, target, transform, mask)?;
                continue;
            }
            if !matches!(tag, "path" | "clip-path") {
                continue;
            }
            self.paths = self.paths.checked_sub(1).ok_or(Error::TooLarge)?;
            let Some(path) = geometry(child, &mut self.segments)? else {
                if tag == "clip-path" {
                    break;
                }
                continue;
            };
            let path = path.transform(matrix).ok_or(Error::InvalidData)?;
            if path.points().iter().any(|pt| pt.x.abs() > 1_000_000. || pt.y.abs() > 1_000_000.) {
                return Err(Error::TooLarge);
            }
            let rule = match attr(child, "fillType") {
                Some("evenOdd") => FillRule::EvenOdd,
                _ => FillRule::Winding,
            };
            if tag == "clip-path" {
                let mut clip = mask.cloned().or_else(|| Mask::new(target.width(), target.height())).ok_or(Error::InvalidData)?;
                if mask.is_some() {
                    clip.intersect_path(&path, rule, true, Transform::identity());
                } else {
                    clip.fill_path(&path, rule, true, Transform::identity());
                }
                local = Some(clip);
                continue;
            }
            if let Some(mut paint) = self.paint(child, "fillColor", "fillAlpha")? {
                paint.shader.transform(matrix);
                target.fill_path(&path, &paint, rule, Transform::identity(), mask);
            }
            let width = number(child, "strokeWidth", 0.)?;
            if width > 0. {
                if let Some(mut paint) = self.paint(child, "strokeColor", "strokeAlpha")? {
                    paint.shader.transform(matrix);
                    let scale = (matrix.sx * matrix.sy - matrix.kx * matrix.ky).abs() / matrix.sx.hypot(matrix.ky).max(matrix.kx.hypot(matrix.sy));
                    let stroke = Stroke {
                        width: width * scale,
                        miter_limit: number(child, "strokeMiterLimit", 4.)?.clamp(1., 1024.),
                        line_cap: match attr(child, "strokeLineCap") {
                            Some("round") => LineCap::Round,
                            Some("square") => LineCap::Square,
                            _ => LineCap::Butt,
                        },
                        line_join: match attr(child, "strokeLineJoin") {
                            Some("round") => LineJoin::Round,
                            Some("bevel") => LineJoin::Bevel,
                            _ => LineJoin::Miter,
                        },
                        ..Default::default()
                    };
                    if !(0. ..=8192.).contains(&stroke.width) {
                        return Err(Error::TooLarge);
                    }
                    target.stroke_path(&path, &paint, &stroke, Transform::identity(), mask);
                }
            }
        }
        Ok(())
    }
}

fn geometry(node: Xml<'_>, remaining: &mut usize) -> Result<Option<resvg::tiny_skia::Path>> {
    let data = required(node, "pathData")?;
    svg::validate_path(data, remaining)?;
    let mut path = BezPath::new();
    for segment in SimplifyingPathParser::from(data) {
        use SimplePathSegment::*;
        match segment.map_err(|_| Error::InvalidData)? {
            MoveTo { x, y } => path.move_to((x, y)),
            LineTo { x, y } => path.line_to((x, y)),
            Quadratic { x1, y1, x, y } => path.quad_to((x1, y1), (x, y)),
            CurveTo { x1, y1, x2, y2, x, y } => path.curve_to((x1, y1), (x2, y2), (x, y)),
            ClosePath => path.close_path(),
        }
        if path.elements().len() > 16384 {
            return Err(Error::TooLarge);
        }
    }
    if !path.is_finite() {
        return Err(Error::InvalidData);
    }
    let start = number(node, "trimPathStart", 0.)?;
    let end = number(node, "trimPathEnd", 1.)?;
    if start != 0. || end != 1. {
        let offset = number(node, "trimPathOffset", 0.)?;
        path = trim(&path, (start + offset).rem_euclid(1.) as f64, (end + offset).rem_euclid(1.) as f64);
    }
    let mut builder = PathBuilder::new();
    for el in path.iter() {
        match el {
            PathEl::MoveTo(p) => builder.move_to(p.x as f32, p.y as f32),
            PathEl::LineTo(p) => builder.line_to(p.x as f32, p.y as f32),
            PathEl::QuadTo(a, p) => builder.quad_to(a.x as f32, a.y as f32, p.x as f32, p.y as f32),
            PathEl::CurveTo(a, b, p) => builder.cubic_to(a.x as f32, a.y as f32, b.x as f32, b.y as f32, p.x as f32, p.y as f32),
            PathEl::ClosePath => builder.close(),
        }
    }
    Ok(builder.finish())
}

fn trim(path: &BezPath, start: f64, end: f64) -> BezPath {
    const TOLERANCE: f64 = 0.005;
    let segments = kurbo::segments(path.subpaths().next().unwrap_or_default().iter().copied()).map(|seg| (seg, seg.arclen(TOLERANCE))).collect::<Vec<_>>();
    let total = segments.iter().map(|(_, n)| n).sum::<f64>();
    let span = |a: f64, b: f64| {
        let mut offset = 0.;
        let mut result = Vec::<PathSeg>::new();
        for &(seg, length) in &segments {
            let lo = (a * total - offset).max(0.);
            let hi = (b * total - offset).min(length);
            if hi > lo {
                let from = seg.inv_arclen(lo, TOLERANCE);
                let to = seg.inv_arclen(hi, TOLERANCE);
                result.push(seg.subsegment(from..to));
            }
            offset += length;
        }
        result
    };
    if start > end {
        BezPath::from_path_segments(span(start, 1.).into_iter().chain(span(0., end)))
    } else {
        BezPath::from_path_segments(span(start, end).into_iter())
    }
}
