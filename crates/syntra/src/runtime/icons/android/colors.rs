use super::*;
use resvg::tiny_skia::{GradientStop, LinearGradient, Point, RadialGradient, SpreadMode, SweepGradient};

pub(super) fn literal(value: &str) -> Result<Color> {
    match value {
        "@android:color/white" => return Ok(Color::WHITE),
        "@android:color/black" => return Ok(Color::BLACK),
        "@android:color/transparent" => return Ok(Color::TRANSPARENT),
        _ => {}
    }
    let hex = value.strip_prefix('#').ok_or(Error::InvalidData)?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::InvalidData);
    }
    let color = u32::from_str_radix(hex, 16).map_err(|_| Error::InvalidData)?;
    let [a, r, g, b] = match hex.len() {
        3 | 4 => {
            let rgba = if hex.len() == 3 { color | 0xf000 } else { color };
            [12, 8, 4, 0].map(|shift| (((rgba >> shift) & 15u32) * 17) as u8)
        }
        6 => (color | 0xff00_0000).to_be_bytes(),
        8 => color.to_be_bytes(),
        _ => return Err(Error::InvalidData),
    };
    Ok(Color::from_rgba8(r, g, b, a))
}

impl Renderer<'_> {
    pub(super) fn color(&mut self, value: &str) -> Result<Color> {
        if let Shader::SolidColor(color) = self.ink(value)? {
            Ok(color)
        } else {
            Err(Error::InvalidData)
        }
    }

    fn ink(&mut self, value: &str) -> Result<Shader<'static>> {
        self.reference(
            value,
            |_, c| Ok(Shader::SolidColor(c)),
            |renderer, path, bytes| {
                if path.extension().is_none_or(|ext| ext != "xml") {
                    return Err(Error::Unsupported);
                }
                let doc = svg::document(bytes)?;
                renderer.inline(doc.root_element())
            },
        )
    }

    fn inline(&mut self, node: Xml<'_>) -> Result<Shader<'static>> {
        match node.tag_name().name() {
            "gradient" => self.gradient(node, false),
            "selector" => {
                let item = default_item(node)?;
                let mut ink = self.ink(required(item, "color")?)?;
                ink.apply_opacity(number(item, "alpha", 1.)?.clamp(0., 1.));
                Ok(ink)
            }
            "color" => self.ink(node.text().ok_or(Error::InvalidData)?),
            _ => Err(Error::Unsupported),
        }
    }

    pub(super) fn paint(&mut self, node: Xml<'_>, name: &str, alpha: &str) -> Result<Option<Paint<'static>>> {
        let mut shader = if let Some(value) = attr(node, name) {
            self.ink(value)?
        } else if let Some(value) = node.children().find(|child| child.tag_name().name() == "attr" && child.attribute("name").is_some_and(|s| s.rsplit(':').next() == Some(name))) {
            self.inline(value.children().find(Node::is_element).ok_or(Error::InvalidData)?)?
        } else {
            return Ok(None);
        };
        shader.apply_opacity(number(node, alpha, 1.)?.clamp(0., 1.));
        Ok(Some(Paint { shader, ..Default::default() }))
    }

    pub(super) fn gradient(&mut self, node: Xml<'_>, shape: bool) -> Result<Shader<'static>> {
        let mut stops = Vec::new();
        let mut last = 0.;
        for item in node.children().filter(|n| n.has_tag_name("item")) {
            let offset = parse(required(item, "offset")?)?;
            if !(last..=1.).contains(&offset) || stops.len() >= 64 {
                return Err(Error::InvalidData);
            }
            last = offset;
            stops.push(GradientStop::new(offset, self.color(required(item, "color")?)?));
        }
        if stops.is_empty() {
            stops.push(GradientStop::new(0., self.color(required(node, "startColor")?)?));
            if let Some(mid) = attr(node, "centerColor") {
                stops.push(GradientStop::new(0.5, self.color(mid)?));
            }
            stops.push(GradientStop::new(1., self.color(required(node, "endColor")?)?));
        }
        let spread = match attr(node, "tileMode") {
            Some("repeat") => SpreadMode::Repeat,
            Some("mirror") => SpreadMode::Reflect,
            _ => SpreadMode::Pad,
        };
        let center = if shape { Point::from_xy(108. * number(node, "centerX", 0.5)?, 108. * number(node, "centerY", 0.5)?) } else { Point::from_xy(number(node, "centerX", 0.)?, number(node, "centerY", 0.)?) };
        let identity = Transform::identity();
        let shader = match attr(node, "type").unwrap_or("linear") {
            "linear" => {
                let (from, to) = if shape {
                    let angle = number(node, "angle", 0.)?.to_radians();
                    let (a, b) = angle.sin_cos();
                    let span = 54. / a.abs().max(b.abs());
                    (Point::from_xy(54. - span * b, 54. + span * a), Point::from_xy(54. + span * b, 54. - span * a))
                } else {
                    (Point::from_xy(number(node, "startX", 0.)?, number(node, "startY", 0.)?), Point::from_xy(number(node, "endX", 0.)?, number(node, "endY", 0.)?))
                };
                LinearGradient::new(from, to, stops, spread, identity)
            }
            "radial" => RadialGradient::new(center, 0., center, units(required(node, "gradientRadius")?)?, stops, spread, identity),
            "sweep" => SweepGradient::new(center, 0., 360., stops, spread, identity),
            _ => return Err(Error::Unsupported),
        };
        shader.ok_or(Error::InvalidData)
    }
}
