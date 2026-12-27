use super::*;

const MAX_NODES: usize = 24;
const MAX_EDGES: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Shape {
    #[default]
    Box,
    Rounded,
    Decision,
}

#[derive(Default)]
struct Vertex {
    label: String,
    shape: Shape,
    rank: usize,
    area: Rect,
    text: f32,
}

struct Edge {
    from: usize,
    to: usize,
    arrow: bool,
    label: String,
    width: f32,
}

#[derive(Default)]
pub(super) struct Diagram {
    nodes: Vec<Vertex>,
    edges: Vec<Edge>,
    horizontal: bool,
    reverse: bool,
    pub width: f32,
    pub height: f32,
    pub source: String,
}

fn label(raw: &str) -> Option<&str> {
    let text = raw.trim();
    let text = if let Some(quoted) = text.strip_prefix('"') { quoted.strip_suffix('"')? } else { text };
    if text.trim().is_empty() || text.chars().count() > 64 || !text.chars().all(|c| c.is_alphanumeric() || " _-+.,?!:/'=№".contains(c)) {
        return None;
    }
    Some(text)
}

impl Diagram {
    fn node<'a>(&mut self, ids: &mut Vec<&'a str>, line: &mut &'a str) -> Option<usize> {
        let input = line.trim_start();
        let end = input.char_indices().take_while(|(at, c)| c.is_alphanumeric() || *c == '_' || *c == '-' && !input[*at..].starts_with("--")).map(|(_, c)| c.len_utf8()).sum::<usize>();
        let (id, rest) = input.split_at(end);
        if id.is_empty() || id.len() > 64 || matches!(id, "end" | "subgraph" | "click" | "style" | "class" | "classDef" | "linkStyle" | "direction") {
            return None;
        }
        let index = if let Some(i) = ids.iter().position(|v| *v == id) {
            i
        } else {
            if ids.len() >= MAX_NODES {
                return None;
            }
            ids.push(id);
            self.nodes.push(Vertex::default());
            ids.len() - 1
        };
        *line = rest.trim_start();
        for (start, end, shape) in [('[', ']', Shape::Box), ('(', ')', Shape::Rounded), ('{', '}', Shape::Decision)] {
            if let Some(inner) = line.strip_prefix(start) {
                let (raw, tail) = inner.split_once(end)?;
                let name = label(raw)?;
                let node = &mut self.nodes[index];
                if !node.label.is_empty() && (node.shape != shape || node.label != name) {
                    return None;
                }
                node.label = name.to_owned();
                node.shape = shape;
                *line = tail.trim_start();
                break;
            }
        }
        Some(index)
    }

    fn parse(source: &str) -> Option<Self> {
        let mut lines = source.split(['\n', ';']).map(str::trim).filter(|s| !s.is_empty());
        let mut header = lines.next()?.split_whitespace();
        if !matches!(header.next()?, "flowchart" | "graph") {
            return None;
        }
        let direction = header.next()?;
        if !matches!(direction, "LR" | "RL" | "TD" | "TB" | "BT") || header.next().is_some() {
            return None;
        }
        let mut graph = Self { horizontal: matches!(direction, "LR" | "RL"), reverse: matches!(direction, "RL" | "BT"), source: source.into(), ..Self::default() };
        let mut ids = Vec::new();
        for mut line in lines {
            let mut from = graph.node(&mut ids, &mut line)?;
            while !line.is_empty() {
                if graph.edges.len() >= MAX_EDGES {
                    return None;
                }
                let (arrow, text) = if let Some(rest) = line.strip_prefix("-- ") {
                    let (raw, tail) = rest.split_once(" -->")?;
                    line = tail;
                    (true, label(raw)?)
                } else {
                    let arrow = line.starts_with("-->");
                    line = line.strip_prefix(if arrow { "-->" } else { "---" })?;
                    if !arrow && line.starts_with(['x', 'o', '-']) {
                        return None;
                    }
                    let text = if let Some(rest) = line.trim_start().strip_prefix('|') {
                        let (raw, tail) = rest.split_once('|')?;
                        line = tail;
                        label(raw)?
                    } else {
                        ""
                    };
                    (arrow, text)
                };
                let to = graph.node(&mut ids, &mut line)?;
                if from == to || graph.edges.iter().any(|e| e.from == from && e.to == to) {
                    return None;
                }
                graph.edges.push(Edge { from, to, arrow, label: text.into(), width: 0. });
                from = to;
            }
        }
        if graph.edges.is_empty() {
            return None;
        }
        for (node, id) in graph.nodes.iter_mut().zip(ids) {
            if node.label.is_empty() {
                node.label = id.into();
            }
        }
        for _ in 0..graph.nodes.len() {
            let mut changed = false;
            for edge in &graph.edges {
                let rank = graph.nodes[edge.from].rank + 1;
                if graph.nodes[edge.to].rank < rank {
                    graph.nodes[edge.to].rank = rank;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        if graph.edges.iter().any(|e| graph.nodes[e.from].rank + 1 != graph.nodes[e.to].rank) {
            return None;
        }
        Some(graph)
    }

    pub(super) fn layout<B: TextBackend>(ui: &mut Ui<'_, B>, source: &str) -> Option<Self> {
        let _span = syntra_gfx::diagnostics::span("mermaid.layout");
        let mut graph = Self::parse(source)?;
        let k = ui.scale;
        let mut levels = vec![(0f32, 0f32); graph.nodes.iter().map(|n| n.rank).max()? + 1];
        let gap = 22. * k;
        let mut link_gap = 40. * k;
        for edge in graph.edges.iter_mut().filter(|e| !e.label.is_empty()) {
            edge.width = ui.measure(&edge.label, TextRole::Caption).ceil() + 10. * k;
            let along = if graph.horizontal { edge.width } else { ui.line_height(TextRole::Caption) };
            link_gap = link_gap.max(along + 30. * k);
        }
        for node in &mut graph.nodes {
            node.text = ui.measure(&node.label, TextRole::Control).ceil();
            let mut width = (node.text + 30. * k).max(66. * k);
            let mut height = ui.line_height(TextRole::Control) + 15. * k;
            if node.shape == Shape::Decision {
                width = (node.text * 2. + 24. * k).max(90. * k);
                height *= 1.65;
                if width > 260. * k {
                    return None;
                }
            }
            node.area = Rect::new(0., 0., width, height);
            let (along, across) = if graph.horizontal { (width, height) } else { (height, width) };
            let level = &mut levels[node.rank];
            level.0 = level.0.max(along);
            level.1 += across + gap;
        }
        let across = levels.iter().map(|&(_, span)| span).fold(0., f32::max);
        let along = levels.iter().map(|&(size, _)| size).sum::<f32>() + (levels.len() - 1) as f32 * link_gap + 32. * k;
        if across > 2200. * k || along > 3200. * k {
            return None;
        }
        (graph.width, graph.height) = if graph.horizontal { (along, across) } else { (across, along) };
        let mut pos = 16. * k;
        for (rank, &(size, span)) in levels.iter().enumerate() {
            let mut next = (across - span + gap) * 0.5;
            let center = if graph.reverse { along - pos - size * 0.5 } else { pos + size * 0.5 };
            for node in graph.nodes.iter_mut().filter(|n| n.rank == rank) {
                let r = &mut node.area;
                if graph.horizontal {
                    (r.x, r.y) = (center - r.w * 0.5, next);
                    next += r.h + gap;
                } else {
                    (r.x, r.y) = (next, center - r.h * 0.5);
                    next += r.w + gap;
                }
            }
            pos += size + link_gap;
        }
        let mut badges: Vec<Rect> = Vec::new();
        let mut length = 0.;
        for edge in &graph.edges {
            let ((x, y), (a, b)) = graph.ports(edge);
            length += (a - x).hypot(b - y);
            if length > 3600. * k {
                return None;
            }
            if edge.width > 0. {
                let area = graph.badge(edge, ui.line_height(TextRole::Caption));
                if area.x < 0. || area.right() > graph.width || badges.iter().any(|r| r.x < area.right() && area.x < r.right() && r.y < area.bottom() && area.y < r.bottom()) {
                    return None;
                }
                badges.push(area);
            }
        }
        Some(graph)
    }

    fn ports(&self, edge: &Edge) -> ((f32, f32), (f32, f32)) {
        let port = |area: Rect, outgoing: bool| {
            let end = outgoing != self.reverse;
            if self.horizontal {
                (if end { area.right() } else { area.x }, area.y + area.h * 0.5)
            } else {
                (area.x + area.w * 0.5, if end { area.bottom() } else { area.y })
            }
        };
        (port(self.nodes[edge.from].area, true), port(self.nodes[edge.to].area, false))
    }

    fn badge(&self, edge: &Edge, height: f32) -> Rect {
        let ((x, y), (a, b)) = self.ports(edge);
        Rect::new((x + a - edge.width) * 0.5, (y + b - height) * 0.5, edge.width, height)
    }

    pub(super) fn draw<B: TextBackend>(&self, ui: &mut Ui<'_, B>, area: Rect) {
        let k = ui.scale;
        let p = ui.palette;
        let shift = |r: Rect| Rect::new(area.x + r.x, area.y + r.y, r.w, r.h);
        let stroke = 1.4 * k;
        let sign = if self.reverse { -1. } else { 1. };
        let (dx, dy) = if self.horizontal { (sign * k, 0.) } else { (0., sign * k) };
        for edge in &self.edges {
            let ((x, y), (a, b)) = self.ports(edge);
            let (x, y, a, b) = (area.x + x, area.y + y, area.x + a, area.y + b);
            if x == a {
                ui.gfx.dl.rect(Rect::new(x - stroke * 0.5, y.min(b), stroke, (b - y).abs()), p.secondary);
            } else if y == b {
                ui.gfx.dl.rect(Rect::new(x.min(a), y - stroke * 0.5, (a - x).abs(), stroke), p.secondary);
            } else {
                ui.gfx.dl.polyline(&[(x, y), (x + 8. * dx, y + 8. * dy), (a - 8. * dx, b - 8. * dy), (a, b)], stroke, p.secondary);
            }
            if edge.arrow {
                let tip = |side: f32| (a - 7. * dx + side * dy, b - 7. * dy - side * dx);
                ui.gfx.dl.polyline(&[tip(-4.), (a - dx, b - dy), tip(4.)], stroke, p.secondary);
            }
        }
        for edge in self.edges.iter().filter(|e| !e.label.is_empty()) {
            let r = shift(self.badge(edge, ui.line_height(TextRole::Caption)));
            ui.gfx.dl.round_rect(r, p.code, 4. * k);
            ui.label(r.inset(4. * k, 0.), &edge.label, TextRole::Caption, p.secondary);
        }
        for node in &self.nodes {
            let r = shift(node.area);
            let (x, y) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
            if node.shape == Shape::Decision {
                ui.gfx.dl.polyline(&[(x, r.y), (r.right(), y), (x, r.bottom()), (r.x, y), (x, r.y)], stroke, p.accent);
            } else {
                let radius = if node.shape == Shape::Box { 3. * k } else { r.h * 0.5 };
                ui.gfx.dl.round_rect(r, p.input, radius);
                ui.gfx.dl.outline(r, p.accent, radius, stroke);
            }
            ui.label(r.inset((r.w - node.text) * 0.5 - k, 0.), &node.label, TextRole::Control, p.text);
        }
    }

    pub(super) fn heap(&self) -> usize {
        size_of::<Self>() + self.source.capacity() + self.nodes.capacity() * size_of::<Vertex>() + self.edges.capacity() * size_of::<Edge>() + self.nodes.iter().map(|n| n.label.capacity()).sum::<usize>() + self.edges.iter().map(|e| e.label.capacity()).sum::<usize>()
    }
}
