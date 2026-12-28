use super::*;
use syntra_core::records::ActivityDetail;
use syntra_core::transcript::WorkItem;

#[derive(Clone, Copy)]
pub(in crate::transcript) enum Entry {
    Operation(usize),
    Image(usize),
    Agent(usize),
    Reasoning(usize, usize),
}

#[derive(Clone, Copy, PartialEq)]
enum Category {
    Commands,
    Files,
    Changes,
    Images,
    Agents,
    Tools,
    Reasoning,
}

impl Category {
    fn operation(kind: OperationKind) -> Self {
        use OperationKind::*;
        match kind {
            Command => Self::Commands,
            Read | List | Search => Self::Files,
            Edit | Create | Delete => Self::Changes,
            SpawnAgent | AgentMessage | TaskControl => Self::Agents,
            Browser | Tool | WebFetch | WebSearch => Self::Tools,
        }
    }

    fn icon(self) -> Glyph {
        match self {
            Self::Commands => Glyph::Terminal,
            Self::Files => Glyph::Document,
            Self::Changes => Glyph::Pencil,
            Self::Images => Glyph::Photograph,
            Self::Agents => Glyph::Agent(0),
            Self::Tools => Glyph::Search,
            Self::Reasoning => Glyph::Context,
        }
    }
}

pub(super) fn operation_icon(kind: OperationKind) -> Glyph {
    if kind == OperationKind::Search {
        Glyph::Search
    } else {
        Category::operation(kind).icon()
    }
}

impl Entry {
    fn category(self, group: &WorkGroup, inspected: &HashSet<&syntra_core::ids::NativeId>) -> Category {
        use OperationKind::*;
        match self {
            Self::Operation(i) => {
                let record = &group.operations[i];
                match record.operation.kind {
                    Read if inspected.contains(&record.key) => Category::Images,
                    kind => Category::operation(kind),
                }
            }
            Self::Image(_) => Category::Images,
            Self::Agent(_) => Category::Agents,
            Self::Reasoning(..) => Category::Reasoning,
        }
    }

    fn time(self, group: &WorkGroup) -> i64 {
        match self {
            Self::Operation(i) => group.operations[i].started_ms,
            Self::Image(i) => group.images[i].at_ms,
            Self::Agent(i) => group.agents[i].at_ms,
            Self::Reasoning(..) => i64::MIN,
        }
    }
}

fn events(group: &WorkGroup, ru: bool) -> Vec<Entry> {
    let mut offset = 0;
    let mut notes = group.reasoning.iter().enumerate().map(|(i, note)| {
        let entry = Entry::Reasoning(i, offset);
        offset += pick(note, ru).len() + 1;
        entry
    });
    let mut operations = (0..group.operations.len()).map(Entry::Operation);
    let mut images = (0..group.images.len()).map(Entry::Image);
    let mut agents = (0..group.agents.len()).map(Entry::Agent);
    let mut items: Vec<_> = group
        .order
        .iter()
        .filter_map(|kind| match kind {
            WorkItem::Operation => operations.next(),
            WorkItem::Image => images.next(),
            WorkItem::Agent => agents.next(),
            WorkItem::Reasoning => notes.next(),
        })
        .collect();
    let known = items.len();
    items.extend(notes.chain(operations).chain(images).chain(agents));
    if items.len() != known {
        items.sort_by_key(|event| event.time(group));
    }
    let mut commands = HashSet::new();
    let mut viewed = HashSet::new();
    items.retain(|entry| match *entry {
        Entry::Operation(i) => commands.insert(&group.operations[i].key),
        Entry::Image(i) => viewed.insert(&group.images[i].key),
        _ => true,
    });
    items
}

pub(in crate::transcript) struct Timeline {
    rows: Vec<Row>,
}

enum Row {
    Operation(usize),
    Agent(usize),
    Section(Section),
}

struct Section {
    start: usize,
    items: Vec<Entry>,
    labels: Vec<String>,
    agents: Range<usize>,
    icon: Glyph,
    added: u32,
    removed: u32,
}

impl Timeline {
    pub(in crate::transcript) fn weight(&self) -> usize {
        size_of::<Self>()
            + 16
            + self.rows.capacity() * size_of::<Row>()
            + self
                .rows
                .iter()
                .map(|row| match row {
                    Row::Section(s) => s.items.capacity() * size_of::<Entry>() + s.labels.capacity() * size_of::<String>() + s.labels.iter().map(String::capacity).sum::<usize>(),
                    _ => 0,
                })
                .sum::<usize>()
    }

    pub(in crate::transcript) fn visible(&self, block: BlockId, expanded: &[Expanded], mut visit: impl FnMut(Entry)) {
        for row in &self.rows {
            match row {
                Row::Operation(i) => visit(Entry::Operation(*i)),
                Row::Section(section) if expanded.contains(&section.expand(block)) => section.items.iter().copied().for_each(&mut visit),
                _ => {}
            }
        }
    }

    pub(in crate::transcript) fn new(group: &WorkGroup, detail: ActivityDetail, root: &str, ru: bool) -> Self {
        let mut rows = Vec::new();
        let entries = events(group, ru);
        let inspected = group.images.iter().filter_map(|image| image.operation.as_ref()).collect();
        let mut groups: Vec<(Category, usize, Vec<Entry>)> = Vec::new();
        let flush = |groups: &mut Vec<(Category, usize, Vec<Entry>)>, rows: &mut Vec<Row>| {
            for (category, start, items) in groups.drain(..) {
                if let [Entry::Operation(i)] = items.as_slice() {
                    let r = &group.operations[*i];
                    if (r.operation.kind == OperationKind::Command || browser_label(r, ru).is_some()) && r.result.changes.is_empty() {
                        rows.push(Row::Operation(*i));
                        continue;
                    }
                }
                rows.push(Row::Section(Section::new(group, start, items, root, ru, detail, category)));
            }
        };
        for (start, item) in entries.into_iter().enumerate() {
            let detailed = detail == ActivityDetail::Detailed;
            let category = item.category(group, &inspected);
            let active = matches!(item, Entry::Operation(i) if group.operations[i].result.status == OperationStatus::Running);
            if active || detailed || matches!(item,Entry::Operation(i) if is_sleep(&group.operations[i].operation) || is_automation(&group.operations[i].operation)) {
                flush(&mut groups, &mut rows);
                rows.push(match item {
                    Entry::Operation(i) => Row::Operation(i),
                    Entry::Agent(i) => Row::Agent(i),
                    _ => Row::Section(Section::new(group, start, vec![item], root, ru, detail, category)),
                });
                continue;
            }
            if let Some((_, _, items)) = groups.iter_mut().find(|(kind, ..)| detail == ActivityDetail::Compact || category == *kind) {
                items.push(item);
            } else {
                groups.push((category, start, vec![item]));
            }
        }
        flush(&mut groups, &mut rows);
        Self { rows }
    }
}

impl Section {
    fn expand(&self, block: BlockId) -> Expanded {
        let mut expand = Expanded::new(block, None);
        expand.section = (self.start != 0).then_some(self.start as u32);
        expand
    }

    fn new(group: &WorkGroup, start: usize, items: Vec<Entry>, root: &str, ru: bool, detail: ActivityDetail, category: Category) -> Self {
        let mut subset = WorkGroup::default();
        let mut agents = 0..0;
        for item in &items {
            match *item {
                Entry::Operation(i) => subset.operations.push(group.operations[i].clone()),
                Entry::Image(i) => subset.images.push(group.images[i].clone()),
                Entry::Agent(i) => {
                    if agents.is_empty() {
                        agents.start = i;
                    }
                    agents.end = i + 1;
                }
                Entry::Reasoning(..) => {}
            }
        }
        let summary = Summary::new(&subset, root);
        let WorkSummary { added, removed, .. } = summary.totals;
        let agent_only = !agents.is_empty() && subset.images.is_empty() && subset.operations.iter().all(|r| matches!(r.operation.kind, OperationKind::SpawnAgent | OperationKind::AgentMessage | OperationKind::TaskControl));
        let mut labels = if agent_only { Vec::new() } else { parts(&subset, &summary, ru, root) };
        if detail == ActivityDetail::Detailed {
            if let [image] = subset.images.as_slice() {
                if !image.alt.is_empty() {
                    labels = vec![format!("{} · {}", if ru { "Просмотрел" } else { "Viewed" }, short(&image.alt, 160))];
                }
            }
        }
        let browser = !subset.operations.is_empty() && agents.is_empty() && items.len() == subset.operations.len() && subset.operations.iter().all(|r| browser_label(r, ru).is_some());
        if browser {
            let label = if subset.operations.iter().all(|r| r.result.status == OperationStatus::Failed && r.operation.title == "cua_repl/js" && r.output.text.trim() == "The browser access host is unavailable") {
                if ru {
                    "Хост доступа к браузеру недоступен"
                } else {
                    "Browser access host unavailable"
                }
            } else if ru {
                "Браузер"
            } else {
                "Browser"
            };
            labels = vec![format!("{label} · {}", subset.operations.len())];
        }
        let icon = if browser {
            Glyph::Globe
        } else if category == Category::Files && subset.operations.iter().all(|r| r.operation.kind == OperationKind::Search) {
            Glyph::Search
        } else {
            category.icon()
        };
        Self { start, items, labels, agents, icon, added, removed }
    }
}

impl<B: TextBackend> Builder<'_, '_, '_, B> {
    pub fn work(&mut self, group: &WorkGroup) {
        let timeline = self.cache.summary.get_or_insert_with(|| Rc::new(Timeline::new(group, self.ui.activity_detail, &self.context.root.path, self.ui.russian))).clone();
        if let Some((a, b)) = self.state.selection.filter(|(a, b)| (a.min(b).block..=a.max(b).block).contains(&self.block.id)) {
            let id = self.block.id;
            let view = copy::ActivityView::capture(self.state, self.interact, self.ui.activity_detail, id..=id);
            self.scene.work_selection = Some(view.ranges(&timeline, group, id, (a, b), self.ui.russian));
        }
        let anchor = match self.state.scroll {
            Scroll::Reading { at: TextPosition { block, leaf: Leaf::Operation { index, .. }, .. }, .. } if self.block.id == block => Some(index as usize),
            _ => None,
        };
        for row in &timeline.rows {
            if let Some(anchor) = anchor {
                let here = match row {
                    Row::Operation(i) => *i == anchor,
                    Row::Section(section) => section.items.iter().any(|e| matches!(e, Entry::Operation(i) if *i == anchor)),
                    _ => false,
                };
                if here {
                    self.scene.operation_anchor = Some(self.y);
                }
            }
            match row {
                Row::Operation(i) => {
                    let record = &group.operations[*i];
                    if record.operation.kind == OperationKind::Command && !record.operation.background {
                        let expand = Expanded::new(self.block.id, solo(group).is_none().then_some(*i as u32));
                        let open = self.state.expanded.contains(&expand);
                        let fraction = self.fraction(expand, open);
                        if !open && fraction == 0. && (self.y > self.window.end || self.y + self.px(26.) < self.window.start) {
                            self.y += self.px(26.);
                        } else {
                            self.command_row(record, expand, open, fraction);
                        }
                    } else {
                        self.operation_row(record, *i as u32, false);
                    }
                }
                Row::Agent(i) => self.agent_details(&group.agents[*i..=*i]),
                Row::Section(section) => self.section(group, section),
            }
        }
    }

    fn section(&mut self, group: &WorkGroup, section: &Section) {
        let expand = section.expand(self.block.id);
        let expanded = self.state.expanded.contains(&expand);
        let fraction = self.fraction(expand, expanded);
        self.section_header(group, section, expand, expanded, fraction);
        if fraction == 0. {
            return;
        }
        let start = self.reveal_start();
        let gap = self.px(7.);
        let mut items = section.items.iter().copied().peekable();
        while let Some(item) = items.next() {
            match item {
                Entry::Image(first) => {
                    let mut end = first + 1;
                    while items.next_if(|next| matches!(next, Entry::Image(i) if *i == end)).is_some() {
                        end += 1;
                    }
                    self.thumbnails(&group.images[first..end], first);
                }
                Entry::Agent(i) => self.agent_details(&group.agents[i..=i]),
                Entry::Reasoning(i, offset) => {
                    let text = pick(&group.reasoning[i], self.ui.russian);
                    self.plain(&text, TextRole::Control, self.ui.palette.secondary, gap, self.w - gap, offset);
                }
                Entry::Operation(i) => self.operation_row(&group.operations[i], i as u32, true),
            }
        }
        self.reveal_end(start, fraction);
    }

    fn section_header(&mut self, group: &WorkGroup, section: &Section, expand: Expanded, expanded: bool, fraction: f32) {
        let p = self.ui.palette;
        let role = TextRole::Control;
        let agents = &group.agents[section.agents.clone()];
        let gap = self.px(7.);
        let row = self.rect(26.);
        let start = if section.labels.is_empty() {
            self.agent_icons(agents, row)
        } else {
            self.item(Rect::new(0., row.y, self.px(16.), row.h), Draw::Glyph(section.icon, p.secondary), None);
            self.px(22.)
        };
        let mut tail = Vec::new();
        let single = expanded && matches!(section.items.as_slice(), [Entry::Operation(i)] if group.operations[*i].result.changes.len() == 1 && (is_edit(&group.operations[*i]) || self.state.expanded.contains(&Expanded::new(self.block.id, Some(*i as u32)))));
        if (section.added > 0 || section.removed > 0) && !single {
            tail.push((format!("+{}", section.added), p.green));
            tail.push((format!("−{}", section.removed), p.red));
        }
        let room = (self.w - start - self.px(20.)).max(0.);
        let mut suffix = tail.iter().map(|(s, _)| self.ui.measure(s, role) + gap).sum::<f32>();
        let mut labels = section.labels.clone();
        let line = activity::AgentLine::new(self.ui, agents, room - suffix);
        if !agents.is_empty() {
            labels.push(line.text.clone());
        }
        let first = labels.join(" · ");
        let mut name = first.clone();
        for (text, _) in &tail {
            let _ = write!(name, " {text}");
        }
        if suffix > room {
            tail.clear();
            suffix = 0.;
        }
        let split = self.ui.measure(&first, role) + suffix > room && (labels.len() > 1 || !tail.is_empty());
        let mut lines = vec![first];
        if split {
            let mut first = String::new();
            while let Some(label) = labels.first() {
                let next = if first.is_empty() { label.clone() } else { format!("{first} · {label}") };
                if !first.is_empty() && self.ui.measure(&next, role) > room {
                    break;
                }
                first = next;
                labels.remove(0);
            }
            lines[0] = truncate(self.ui, first, room);
            let remaining = (room - suffix).max(0.);
            lines.push(if remaining >= self.ui.measure("…", role) { truncate(self.ui, labels.join(" · "), remaining) } else { String::new() });
        } else {
            lines[0] = truncate(self.ui, std::mem::take(&mut lines[0]), room);
        }
        let mut x = start;
        let mut links = None;
        for (i, label) in lines.into_iter().enumerate() {
            let width = self.ui.measure(&label, role).min(if split && i == 1 { (room - suffix).max(0.) } else { room });
            let rect = Rect::new(start, row.y + row.h * i as f32, width + 1., row.h);
            if !line.text.is_empty() && label.ends_with(&line.text) {
                let left = self.ui.measure(&label[..label.len() - line.text.len()], role);
                links = Some(Rect::new(start + left, rect.y, width - left, rect.h));
            }
            self.label(rect, label, role, p.secondary);
            x = start + width;
            self.y = rect.y;
        }
        for (text, c) in tail {
            if x > start {
                x += gap;
            }
            let remaining = (start + room - x).max(0.);
            let text = truncate(self.ui, text, remaining);
            let w = self.ui.measure(&text, role).min(remaining);
            self.label(Rect::new(x, self.y, w + 1., row.h), text, role, c);
            x += w;
        }
        self.item(Rect::new(x + gap, self.y, self.px(12.), row.h), Draw::Disclosure(expanded, fraction, p.secondary), None);
        self.y += row.h;
        self.item(Rect { h: self.y - row.y, ..row }, Draw::Target(name, None, None), Some(Action::Expand(expand)));
        if let Some(bounds) = links {
            self.agent_links(agents, line, bounds);
        }
    }
}
