use syntra_gfx::input::CursorIcon;
use syntra_gfx::render::Rect;

#[derive(Clone, Debug)]
pub struct Hit<A> {
    pub area: Rect,
    pub action: A,
    pub cursor: CursorIcon,
    pub layer: u8,
}

#[derive(Clone, Debug)]
pub struct HitMap<A> {
    entries: Vec<Hit<A>>,
    layer: u8,
    clip: Option<Rect>,
}

impl<A> Default for HitMap<A> {
    fn default() -> Self {
        Self { entries: Vec::new(), layer: 0, clip: None }
    }
}

impl<A> HitMap<A> {
    pub fn clear(&mut self) {
        self.entries.clear();
        self.layer = 0;
        self.clip = None;
    }

    pub fn set_layer(&mut self, layer: u8) {
        self.layer = layer;
    }

    pub fn set_clip(&mut self, clip: Option<Rect>) {
        self.clip = clip;
    }

    pub fn add(&mut self, area: Rect, cursor: CursorIcon, action: A) {
        let area = match self.clip {
            Some(clip) => {
                let (x, y) = (area.x.max(clip.x), area.y.max(clip.y));
                Rect::new(x, y, area.right().min(clip.right()) - x, area.bottom().min(clip.bottom()) - y)
            }
            None => area,
        };
        if area.w > 0.0 && area.h > 0.0 {
            self.entries.push(Hit { area, action, cursor, layer: self.layer });
        }
    }

    pub fn at(&self, x: f32, y: f32) -> Option<&Hit<A>> {
        let mut best: Option<&Hit<A>> = None;
        for hit in self.entries.iter().rev().filter(|hit| hit.area.contains(x, y)) {
            if best.is_none_or(|known| hit.layer > known.layer) {
                best = Some(hit);
            }
        }
        best
    }

    pub fn iter(&self) -> impl Iterator<Item = &Hit<A>> {
        self.entries.iter()
    }
}
