use syntra_core::document::BlockMeta;
use syntra_core::transcript::BlockKind;

const GROUP: usize = u32::BITS as usize;

#[derive(Default)]
struct Group {
    heights: [f32; GROUP],
    measured: u32,
    sum: f64,
}

#[derive(Default)]
pub(super) struct Heights {
    tree: Vec<Group>,
    len: usize,
    measured_height: f64,
    pub revision: u64,
    columns: u32,
    line: f32,
    collapse_prompts: bool,
}

impl Heights {
    pub fn build(metas: &[BlockMeta], width: f32, scale: f32, collapse_prompts: bool) -> Self {
        let mut h = Self { collapse_prompts, ..Self::default() };
        h.rebuild(metas, width, scale);
        h
    }

    pub fn rebuild(&mut self, metas: &[BlockMeta], width: f32, scale: f32) {
        self.columns = (width / (7.5 * scale)).max(8.) as u32;
        self.line = 22. * scale;
        self.len = metas.len();
        self.measured_height = 0.;
        self.revision = self.revision.wrapping_add(1);
        self.tree.clear();
        self.tree.reserve_exact(self.len.div_ceil(GROUP));
        for chunk in metas.chunks(GROUP) {
            let mut group = Group::default();
            for (height, &meta) in group.heights.iter_mut().zip(chunk) {
                *height = self.estimate(meta);
                group.sum += *height as f64;
            }
            self.tree.push(group);
        }
        for i in 0..self.tree.len() {
            let parent = i | (i + 1);
            if parent < self.tree.len() {
                self.tree[parent].sum += self.tree[i].sum
            }
        }
    }

    fn estimate(&self, meta: BlockMeta) -> f32 {
        match meta.kind {
            BlockKind::Assistant if meta.bytes == 0 => 0.,
            BlockKind::Work => 36.,
            BlockKind::Approval => 128.,
            BlockKind::Image => 180.,
            BlockKind::Boundary => 36.,
            _ => {
                let chrome = match meta.kind {
                    BlockKind::User => 78.,
                    BlockKind::Assistant => 46.,
                    _ => 12.,
                };
                let lines = meta.lines.max(meta.bytes.div_ceil(self.columns)).max(1);
                if self.collapse_prompts && meta.kind == BlockKind::User && lines > super::prompts::LIMIT as u32 {
                    super::prompts::PREVIEW as f32 * self.line + chrome + 26.
                } else {
                    lines as f32 * self.line + chrome
                }
            }
        }
    }

    pub fn restore_expanded(&mut self, metas: &[BlockMeta], expanded: &[crate::model::Expanded]) {
        if self.collapse_prompts {
            for entry in expanded {
                let i = entry.block.0 as usize;
                if let Some(meta) = metas.get(i).filter(|m| m.kind == BlockKind::User) {
                    let height = meta.lines.max(meta.bytes.div_ceil(self.columns)).max(1) as f32 * self.line + 78.;
                    self.update(i, height, false);
                }
            }
        }
    }

    pub fn invalidate(&mut self, i: usize, metas: &[BlockMeta]) {
        if i < self.len() {
            if let Some(meta) = metas.get(i) {
                self.update(i, self.estimate(*meta), false)
            }
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }
    pub fn height(&self, i: usize) -> f64 {
        self.tree[i / GROUP].heights[i % GROUP] as f64
    }
    pub fn bytes(&self) -> usize {
        self.tree.capacity() * size_of::<Group>()
    }
    pub fn extend(&mut self, metas: &[BlockMeta]) {
        let groups = metas.len().div_ceil(GROUP);
        if groups > self.tree.capacity() {
            self.tree.reserve_exact((groups - self.tree.len()).max(self.tree.len() / 16).max(1));
        }
        for &meta in &metas[self.len()..] {
            let i = self.len / GROUP;
            let slot = self.len % GROUP;
            if slot == 0 {
                let sum = self.prefix(i) - self.prefix(i & (i + 1));
                self.tree.push(Group { sum, ..Group::default() });
            }
            let height = self.estimate(meta);
            self.tree[i].heights[slot] = height;
            self.tree[i].sum += height as f64;
            self.len += 1;
            self.revision = self.revision.wrapping_add(1);
        }
    }
    pub fn measured_height(&self) -> f64 {
        self.measured_height
    }
    pub fn set(&mut self, i: usize, v: f32) {
        self.update(i, v, true)
    }
    pub fn update(&mut self, i: usize, v: f32, measured: bool) {
        let mut group = i / GROUP;
        let slot = i % GROUP;
        let bit = 1 << slot;
        let entry = &mut self.tree[group];
        let before = entry.heights[slot] as f64;
        let delta = v as f64 - before;
        let was_measured = entry.measured & bit != 0;
        if delta == 0. && was_measured == measured {
            return;
        }
        if was_measured {
            self.measured_height -= before;
            entry.measured &= !bit;
        }
        if measured {
            self.measured_height += v as f64;
            entry.measured |= bit;
        }
        self.revision = self.revision.wrapping_add(1);
        entry.heights[slot] = v;
        while group < self.tree.len() {
            self.tree[group].sum += delta;
            group |= group + 1
        }
    }
    fn prefix(&self, mut end: usize) -> f64 {
        let mut y = 0.;
        while end != 0 {
            y += self.tree[end - 1].sum;
            end &= end - 1;
        }
        y
    }
    pub fn top(&self, end: usize) -> f64 {
        if end >= self.len {
            return self.prefix(self.tree.len());
        }
        let group = end / GROUP;
        self.prefix(group) + self.tree[group].heights[..end % GROUP].iter().map(|&v| v as f64).sum::<f64>()
    }
    pub fn at(&self, mut y: f64) -> usize {
        let mut step = self.tree.len().next_power_of_two();
        let mut i = 0;
        while step > 0 {
            if i + step <= self.tree.len() && self.tree[i + step - 1].sum <= y {
                y -= self.tree[i + step - 1].sum;
                i += step
            }
            step >>= 1;
        }
        if let Some(group) = self.tree.get(i) {
            for (slot, &height) in group.heights.iter().enumerate() {
                if y < height as f64 {
                    return i * GROUP + slot;
                }
                y -= height as f64;
            }
        }
        self.len.saturating_sub(1)
    }
}
