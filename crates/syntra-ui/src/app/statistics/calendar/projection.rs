use super::*;
use syntra_gfx::render::DrawList;

type Point = (f32, f32);
type Face = [Point; 4];

#[derive(Default)]
pub(in crate::app::statistics) struct Cache {
    geometry: Option<Layout>,
    pub(super) columns: Vec<Column>,
    pub(in crate::app::statistics) clip: Rect,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Layout {
    pub origin: Point,
    pub width: f32,
    pub scale: f32,
    pub flat_pitch: f32,
    pub pan: f32,
    pub t: f32,
}

pub(super) struct Column {
    pub index: usize,
    pub level: Option<usize>,
    pub bounds: Rect,
    top: Face,
    rise: f32,
}

impl Cache {
    pub(super) fn project(&mut self, r: &Report, layout: Layout) {
        if self.geometry == Some(layout) {
            return;
        }
        self.geometry = Some(layout);
        self.columns.clear();
        let Layout { origin: (x, y), width, scale, flat_pitch, pan, t } = layout;
        let weeks = (r.weekday + r.days.len()).div_ceil(7) as f32;
        let peak = r.days.values().map(|d| d.turns).max().unwrap_or_default();
        let extent = weeks + 7.;
        let height = width / 1.65;
        let unit = (0.85 * width / (0.8660254 * extent)).min(height / (0.5 * extent + 7.));
        let ax = unit * 0.8660254;
        let base_x = x + (width - ax * extent) * 0.5 + 7. * ax;
        let base_y = y + (height - unit * (0.5 * extent + 6.)) * 0.5 + 6. * unit;
        for (index, (date, day)) in r.days.iter().enumerate() {
            let i = index + r.weekday;
            let col = (i / 7) as f32;
            let row = (i % 7) as f32;
            let tracked = !r.first.is_empty() && date >= &r.first && date <= &r.today;
            let ratio = if peak == 0 || !tracked { 0. } else { (day.turns as f32 / peak as f32).sqrt() };
            let tile = 0.9;
            let rise = unit * (6. * tile * ratio).max(0.14) * t;
            let point = |(u, v): Point| {
                let fx = x + 32. * scale + col * flat_pitch + u * (flat_pitch - 3. * scale) - pan;
                let fy = y + 23. * scale + row * flat_pitch + v * (flat_pitch - 3. * scale);
                let sx = base_x + ax * (col - row + tile * (u - v));
                let sy = base_y + 0.5 * unit * (col + row + tile * (u + v));
                (fx * (1. - t) + sx * t, fy * (1. - t) + sy * t - rise)
            };
            let top = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)].map(point);
            let [a, b, c, d] = top;
            let bounds = Rect::new(d.0, a.1, b.0 - d.0, c.1 - a.1 + rise);
            self.columns.push(Column { index, level: tracked.then(|| intensity(day.turns, peak)), bounds, top, rise });
        }
        if t > 0. {
            self.columns.sort_unstable_by_key(|c| {
                let i = c.index + r.weekday;
                (i / 7 + i % 7, i)
            });
        }
    }

    pub(in crate::app::statistics) fn bounds(&self, index: usize) -> Option<Rect> {
        self.columns.iter().find(|c| c.index == index).map(|c| c.bounds)
    }

    pub(in crate::app::statistics) fn pick(&self, x: f32, y: f32) -> Option<usize> {
        if !self.clip.contains(x, y) {
            return None;
        }
        self.columns.iter().rev().find(|c| c.bounds.contains(x, y) && c.faces().iter().any(|f| inside(f, (x, y)))).map(|c| c.index)
    }
}

fn inside(face: &Face, point: Point) -> bool {
    let cross = |a: Point, b: Point| (b.0 - a.0) * (point.1 - a.1) - (b.1 - a.1) * (point.0 - a.0);
    let edges = [0, 1, 2, 3].map(|i| cross(face[i], face[(i + 1) % 4]));
    edges.iter().all(|&e| e >= 0.) && edges.iter().any(|&e| e > 0.)
}

fn fill(dl: &mut DrawList, face: Face, color: Color) {
    let mut xs = face.map(|(x, _)| x);
    xs.sort_unstable_by(f32::total_cmp);
    for pair in xs.windows(2) {
        let (x, end) = (pair[0], pair[1]);
        if end <= x {
            continue;
        }
        let mut left = (x, f32::INFINITY, f32::NEG_INFINITY);
        let mut right = (end, f32::INFINITY, f32::NEG_INFINITY);
        for i in 0..4 {
            let ((a, b), (c, d)) = (face[i], face[(i + 1) % 4]);
            if a.min(c) > x || a.max(c) < end {
                continue;
            }
            for p in [&mut left, &mut right] {
                let v = b + (d - b) * ((p.0 - a) / (c - a));
                p.1 = p.1.min(v);
                p.2 = p.2.max(v);
            }
        }
        dl.band(left, right, color, [1., 1.]);
    }
}

impl Column {
    fn faces(&self) -> [Face; 3] {
        let [_, b, c, d] = self.top;
        let down = |(x, y): Point| (x, y + self.rise);
        [self.top, [d, c, down(c), down(d)], [c, b, down(b), down(c)]]
    }

    pub(super) fn draw(&self, dl: &mut DrawList, color: Color, outline: Option<Color>, k: f32) {
        let [top, front, side] = self.faces();
        if self.rise > 0. {
            fill(dl, front, navigation::mix(color, Color::rgb(0), 0.18));
            fill(dl, side, navigation::mix(color, Color::rgb(0), 0.34));
        }
        fill(dl, top, color);
        if let Some(ink) = outline {
            let stroke = 1.5 * k;
            let [a, b, _, d] = top;
            if self.rise > 0. {
                dl.stroke_path(&[a, b, side[2], side[3], front[3], d, a], stroke, ink);
            } else {
                let q = self.bounds.inset(stroke * 0.5, stroke * 0.5);
                dl.stroke_path(&[(q.x, q.y), (q.right(), q.y), (q.right(), q.bottom()), (q.x, q.bottom()), (q.x, q.y)], stroke, ink);
            }
        }
    }
}

#[cfg(test)]
mod tests;
