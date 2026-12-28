use super::*;

pub(super) const MAX_DEPTH: usize = 40;

impl Node {
    pub(super) fn find_map<'a, T>(&'a self, f: &impl Fn(&'a Pane) -> Option<T>) -> Option<T> {
        match self {
            Self::Pane(p) => f(p),
            Self::Split(s) => s.children.iter().find_map(|child| child.find_map(f)),
        }
    }

    pub(super) fn find(&self, f: &impl Fn(&Pane) -> bool) -> Option<&Pane> {
        self.find_map(&|p| f(p).then_some(p))
    }

    pub(super) fn leaf_mut(&mut self, id: PaneId) -> Option<&mut Self> {
        match self {
            Self::Pane(p) if p.id == id => Some(self),
            Self::Pane(_) => None,
            Self::Split(s) => s.children.iter_mut().find_map(|child| child.leaf_mut(id)),
        }
    }

    pub(super) fn depth(&self) -> usize {
        match self {
            Self::Pane(_) => 0,
            Self::Split(s) => 1 + s.children.iter().map(Self::depth).fold(0, usize::max),
        }
    }

    fn leaf_depth(&self, id: PaneId, axis: Axis) -> Option<usize> {
        match self {
            Self::Pane(p) => (p.id == id).then_some(1),
            Self::Split(s) => s.children.iter().find_map(|child| {
                let depth = child.leaf_depth(id, axis)?;
                Some(if s.axis == axis && matches!(child, Self::Pane(_)) { 1 } else { depth + 1 })
            }),
        }
    }

    pub(super) fn compact(&mut self) -> bool {
        let Self::Split(s) = self else {
            return matches!(self, Self::Pane(p) if !p.tabs.is_empty());
        };
        s.normalise();
        let mut i = 0;
        while i < s.children.len() {
            if !s.children[i].compact() {
                s.children.remove(i);
                s.weights.remove(i);
            } else if matches!(&s.children[i], Self::Split(nested) if nested.axis == s.axis) {
                if let Self::Split(nested) = s.children.remove(i) {
                    let weight = s.weights.remove(i);
                    let count = nested.children.len();
                    s.children.splice(i..i, nested.children);
                    s.weights.splice(i..i, nested.weights.into_iter().map(|w| w * weight));
                    i += count;
                }
            } else {
                i += 1;
            }
        }
        match s.children.len() {
            0 => false,
            1 => {
                *self = s.children.remove(0);
                true
            }
            _ => {
                s.normalise();
                true
            }
        }
    }

    fn parent_of(&mut self, pane: PaneId) -> Option<&mut Split> {
        let Self::Split(split) = self else { return None };
        if split.children.iter().any(|child| matches!(child, Self::Pane(p) if p.id == pane)) {
            return Some(split);
        }
        split.children.iter_mut().find_map(|child| child.parent_of(pane))
    }

    pub(super) fn split_mut(&mut self, path: &[usize]) -> Result<&mut Split, LayoutError> {
        let Self::Split(s) = self else { return Err(LayoutError::InvalidPath) };
        match path.split_first() {
            Some((&index, rest)) => s.children.get_mut(index).ok_or(LayoutError::InvalidPath)?.split_mut(rest),
            None => Ok(s),
        }
    }
}

impl Split {
    fn valid(&self, weights: &[f32]) -> bool {
        self.children.len() == weights.len() && weights.iter().all(|w| w.is_finite() && *w > 0.0)
    }

    fn is_even(&self) -> bool {
        const TOLERANCE: f32 = 0.01;
        let share = 1.0 / self.children.len().max(1) as f32;
        self.weights.iter().all(|weight| (weight - share).abs() <= share * TOLERANCE)
    }

    fn equalise(&mut self) {
        self.weights.resize(self.children.len(), 0.0);
        self.weights.fill(1.0 / self.children.len() as f32);
    }

    pub(super) fn normalise(&mut self) {
        if !self.valid(&self.weights) {
            self.equalise();
            return;
        }
        let sum: f64 = self.weights.iter().copied().map(f64::from).sum();
        if (sum - 1.0).abs() > f64::from(f32::EPSILON) {
            for w in &mut self.weights {
                *w = (f64::from(*w) / sum).max(f64::from(f32::MIN_POSITIVE)) as f32;
            }
        }
    }
}

impl Layout {
    pub(super) fn validate(&self, destination: Destination) -> Result<(), LayoutError> {
        let depth = match destination {
            Destination::Strip { pane, index } => {
                if index > self.pane(pane)?.tabs.len() {
                    return Err(LayoutError::InvalidIndex(index));
                }
                return Ok(());
            }
            Destination::Edge { pane, side } => self.root.leaf_depth(pane, side.axis()).ok_or(LayoutError::UnknownPane(pane))?,
            Destination::Root { side } => self.root.depth() + usize::from(!matches!(&self.root, Node::Split(s) if s.axis == side.axis())),
        };
        if depth > MAX_DEPTH {
            Err(LayoutError::TooDeep)
        } else {
            Ok(())
        }
    }

    pub(super) fn collapse_empty(&mut self, source: PaneId) {
        if matches!(self.root, Node::Split(_)) && self.pane(source).is_ok_and(|p| p.tabs.is_empty()) {
            self.root.compact();
            self.history.retain(|&id| id != source);
            if let Some(&last) = self.history.last() {
                self.focused = last;
            }
        }
    }

    pub(super) fn place(&mut self, tab: Tab, destination: Destination) -> Result<(), LayoutError> {
        let (target, side) = match destination {
            Destination::Strip { pane, index } => {
                self.pane_mut(pane)?.insert(tab, index);
                return self.activate(tab.id);
            }
            Destination::Edge { pane, side } => (Some(pane), side),
            Destination::Root { side } => (None, side),
        };
        if let Node::Pane(p) = &mut self.root {
            if p.tabs.is_empty() {
                p.insert(tab, 0);
                return self.activate(tab.id);
            }
        }
        let mut id = PaneId::fresh();
        while self.pane(id).is_ok() || self.closed.iter().any(|entry| entry.pane == id) {
            id = PaneId::fresh();
        }
        let row = match target {
            Some(pane) => self.root.parent_of(pane),
            None => match &mut self.root {
                Node::Split(split) => Some(split),
                Node::Pane(_) => None,
            },
        };
        let row = row.filter(|split| split.axis == side.axis());
        let even = row.as_ref().is_some_and(|split| split.is_even());
        let share = row.filter(|_| target.is_none()).map_or(0.5, |split| 1. / (split.children.len() + 1) as f32);
        let node = match target {
            Some(pane) => self.root.leaf_mut(pane).ok_or(LayoutError::UnknownPane(pane))?,
            None => &mut self.root,
        };
        let pane = Node::Pane(Pane { id, tabs: vec![tab], active: Some(tab.id) });
        let weights = if side.before() { vec![share, 1. - share] } else { vec![1. - share, share] };
        let old = std::mem::replace(node, Node::Split(Split { axis: side.axis(), weights, children: Vec::new() }));
        if let Node::Split(s) = node {
            s.children = if side.before() { vec![pane, old] } else { vec![old, pane] };
        }
        self.root.compact();
        if even {
            if let Some(split) = self.root.parent_of(id) {
                split.equalise();
            }
        }
        self.focus(id)
    }

    pub fn equalise(&mut self, path: &[usize]) -> Result<(), LayoutError> {
        self.root.split_mut(path)?.equalise();
        Ok(())
    }

    pub fn set_weights(&mut self, path: &[usize], weights: &[f32]) -> Result<(), LayoutError> {
        let s = self.root.split_mut(path)?;
        if !s.valid(weights) {
            return Err(LayoutError::InvalidWeights);
        }
        s.weights.copy_from_slice(weights);
        s.normalise();
        Ok(())
    }
}
