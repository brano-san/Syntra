use super::*;
use syntra_gfx::render::DrawList;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Symbol {
    Plus,
    Close,
    More,
}

fn center(x: f32, y: f32) -> (f32, f32) {
    ((x * 2.).round() * 0.5, (y * 2.).round() * 0.5)
}

impl Symbol {
    pub(crate) fn draw(self, dl: &mut DrawList, area: Rect, size: f32, color: Color) {
        let (x, y) = center(area.x + area.w * 0.5, area.y + area.h * 0.5);
        let k = size.min(area.w).min(area.h) / 16.;
        let mut line = |dx: f32, dy: f32| dl.polyline(&[(x - dx * k, y - dy * k), (x + dx * k, y + dy * k)], 1.5 * k, color);
        match self {
            Self::Plus => {
                line(5., 0.);
                line(0., 5.);
            }
            Self::Close => {
                line(4.5, 4.5);
                line(-4.5, 4.5);
            }
            Self::More => {
                for dx in [-4., 0., 4.] {
                    dl.circle(Rect::new(x + (dx - 1.25) * k, y - 1.25 * k, 2.5 * k, 2.5 * k), color);
                }
            }
        }
    }
}

pub(crate) fn disclosure(dl: &mut DrawList, x: f32, y: f32, scale: f32, angle: f32, color: Color) {
    dl.chevron(center(x, y), 8. * scale, angle, 1.3 * scale, color);
}

fn stroke(dl: &mut DrawList, x: f32, y: f32, scale: f32, positive: bool, color: Color) {
    let (x, y) = center(x, y);
    let extent = 3. * scale;
    dl.polyline(&[(x - extent, y), (x + extent, y)], 1.35 * scale, color);
    if positive {
        dl.polyline(&[(x, y - extent), (x, y + extent)], 1.35 * scale, color);
    }
}

fn parts(label: &str) -> Option<(&str, &str, &str, &str)> {
    let plus = label.find('+')?;
    let minus = label[plus..].find('−')? + plus;
    let left = label[plus..minus].trim_end();
    let rest = &label[minus..];
    let (right, suffix) = rest.split_at(rest.find(' ').unwrap_or(rest.len()));
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == '\u{202f}');
    (digits(&left[1..]) && digits(&right['−'.len_utf8()..])).then_some((&label[..plus], left, right, suffix))
}

impl<B: TextBackend> Ui<'_, B> {
    pub(crate) fn change_width(&mut self, text: &str, role: TextRole) -> f32 {
        if let Some((prefix, plus, minus, suffix)) = parts(text) {
            self.measure(prefix, role).ceil() + self.signed_width(plus) + self.px(6.) + self.signed_width(minus) + self.measure(suffix, role).ceil()
        } else {
            self.measure(text, role)
        }
    }

    pub(crate) fn change_label(&mut self, r: Rect, value: &str, role: TextRole, color: Color) {
        let Some((prefix, plus, minus, suffix)) = parts(value) else {
            self.label(r, value, role, color);
            return;
        };
        let mut x = r.x;
        if !prefix.is_empty() {
            self.label(r, prefix, role, color);
            x += self.measure(prefix, role).ceil();
        }
        for signed in [plus, minus] {
            self.signed_count(Rect::new(x, r.y, (r.right() - x).max(0.), r.h), signed, color);
            x += self.signed_width(signed);
            if signed == plus {
                x += self.px(6.);
            }
        }
        if !suffix.is_empty() && x < r.right() {
            self.label(Rect::new(x, r.y, r.right() - x, r.h), suffix, role, color);
        }
    }

    pub(crate) fn signed_width(&mut self, value: &str) -> f32 {
        9. * self.scale * self.text_scale + self.measure(value.trim_start_matches(['+', '−']), TextRole::Code).ceil()
    }

    pub(crate) fn signed_count(&mut self, r: Rect, value: &str, color: Color) {
        let digits = value.trim_start_matches(['+', '−']);
        let style = self.style(TextRole::Code);
        let metrics = self.gfx.metrics(style);
        let baseline = (r.y + (r.h + metrics.ascent - metrics.descent) * 0.5).round();
        let k = self.scale * self.text_scale;
        if r.w < 9. * k {
            return;
        }
        stroke(&mut self.gfx.dl, r.x + 3.75 * k, baseline - style.px() * 0.35, k, value.starts_with('+'), color);
        self.gfx.text(r.x + 9. * k, baseline, digits, style, color, r.w - 9. * k);
    }
}

#[cfg(test)]
mod tests;
