use syntra_core::document::BlockMeta;
use syntra_core::transcript::BlockKind;

#[derive(Default)]
pub(super) struct Heights {
    values: Vec<f32>,
    tree: Vec<f64>,
    columns: u32,
    line: f32,
}

impl Heights {
    pub fn build(metas: &[BlockMeta], width: f32, scale: f32) -> Self {
        let mut h = Self::default();
        h.rebuild(metas, width, scale);
        h
    }

    pub fn rebuild(&mut self, metas: &[BlockMeta], width: f32, scale: f32) {
        let n = metas.len();
        let h = self;
        h.columns = (width / (7.5 * scale)).max(8.) as u32;
        h.line = 22. * scale;
        h.values.clear();
        h.values.reserve_exact(n);
        h.tree.clear();
        h.tree.resize(n, 0.);
        for (i, &meta) in metas.iter().enumerate() {
            let v = h.estimate(meta);
            h.values.push(v);
            h.tree[i] += v as f64;
            let parent = i | (i + 1);
            if parent < n {
                h.tree[parent] += h.tree[i]
            }
        }
    }

    fn estimate(&self, meta: BlockMeta) -> f32 {
        match meta.kind {
            BlockKind::Work => 36.,
            BlockKind::Approval => 128.,
            BlockKind::Image => 180.,
            BlockKind::Boundary => 36.,
            _ => meta.lines.max(meta.bytes.div_ceil(self.columns)).max(1) as f32 * self.line + if meta.kind == BlockKind::User { 48. } else { 12. },
        }
    }

    pub fn invalidate(&mut self, i: usize, metas: &[BlockMeta]) {
        if i < self.len() {
            if let Some(meta) = metas.get(i) {
                self.set(i, self.estimate(*meta))
            }
        }
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }
    pub fn bytes(&self) -> usize {
        self.values.capacity() * 4 + self.tree.capacity() * 8
    }
    pub fn extend(&mut self, metas: &[BlockMeta]) {
        for &meta in &metas[self.len()..] {
            let i = self.len();
            let height = self.estimate(meta);
            self.tree.push(self.top(i) - self.top(i & (i + 1)) + height as f64);
            self.values.push(height);
        }
    }
    pub fn set(&mut self, mut i: usize, v: f32) {
        let delta = v as f64 - self.values[i] as f64;
        if delta == 0. {
            return;
        }
        self.values[i] = v;
        while i < self.len() {
            self.tree[i] += delta;
            i |= i + 1
        }
    }
    pub fn top(&self, mut end: usize) -> f64 {
        end = end.min(self.len());
        let mut y = 0.;
        while end != 0 {
            y += self.tree[end - 1];
            end &= end - 1;
        }
        y
    }
    pub fn at(&self, mut y: f64) -> usize {
        let mut step = self.len().next_power_of_two();
        let mut i = 0;
        while step > 0 {
            if i + step <= self.len() && self.tree[i + step - 1] <= y {
                y -= self.tree[i + step - 1];
                i += step
            }
            step >>= 1;
        }
        i.min(self.len().saturating_sub(1))
    }
}
