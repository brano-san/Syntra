use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(in crate::app) enum State {
    Running,
    Idle,
    Paused,
    Question,
    Permission,
    Completed,
    Failed,
    Lost,
    Stopped,
}

pub(super) const STATES: [State; 9] = [State::Running, State::Idle, State::Paused, State::Question, State::Permission, State::Completed, State::Failed, State::Lost, State::Stopped];

impl State {
    fn of(w: &Worker, c: &Chat) -> Self {
        match w.status {
            WorkerStatus::Running | WorkerStatus::Idle => {
                if let Some(a) = c.status.approvals.iter().find(|a| !a.answered && a.worker.as_ref() == Some(&w.id)) {
                    if matches!(a.request.subject, ApprovalSubject::Questions(_)) {
                        Self::Question
                    } else {
                        Self::Permission
                    }
                } else if w.status == WorkerStatus::Idle {
                    Self::Idle
                } else {
                    Self::Running
                }
            }
            WorkerStatus::Paused => Self::Paused,
            WorkerStatus::Completed => Self::Completed,
            WorkerStatus::Failed => Self::Failed,
            WorkerStatus::Lost => Self::Lost,
            WorkerStatus::Stopped => Self::Stopped,
        }
    }

    pub(super) fn label(self, l: Lang) -> &'static str {
        match self {
            Self::Running => l.t(L::Running),
            Self::Paused => l.t(L::WorkerPaused),
            Self::Idle => {
                if l.0 {
                    "Ожидание"
                } else {
                    "Waiting"
                }
            }
            Self::Question => {
                if l.0 {
                    "Требуется ответ"
                } else {
                    "Needs input"
                }
            }
            Self::Permission => {
                if l.0 {
                    "Нужно разрешение"
                } else {
                    "Needs permission"
                }
            }
            Self::Completed => {
                if l.0 {
                    "Завершено"
                } else {
                    "Completed"
                }
            }
            Self::Failed => l.t(L::ChatFailed),
            Self::Lost => l.t(L::Lost),
            Self::Stopped => l.t(L::Stopped),
        }
    }
    pub(super) fn color<B: TextBackend>(self, ui: &Ui<'_, B>) -> Color {
        let p = ui.palette;
        match self {
            Self::Running => p.blue,
            Self::Completed => p.green,
            Self::Failed | Self::Lost => p.red,
            Self::Permission | Self::Question | Self::Idle | Self::Paused => p.amber,
            Self::Stopped => p.secondary,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) enum Op {
    Fold { kind: WorkerKind, active: bool },
    Search,
    Clear,
    Filter,
    Dismiss,
    Reset,
    Type(Option<WorkerKind>),
    Status(Option<State>),
    Copy(WorkerRun),
    Inspect(WorkerRun),
}

#[derive(Default)]
pub(in crate::app) struct List {
    pub(super) entries: Vec<Entry>,
    pub(super) terms: Vec<String>,
    pub(super) kind: Option<WorkerKind>,
    pub(super) states: HashSet<State>,
    pub(super) open: BySection<Option<bool>>,
    pub(super) filtered_closed: BySection<bool>,
    pub(super) explicit: bool,
    pub(super) show: bool,

    pub(super) focus: Option<Op>,
    pub(in crate::app) menu: Option<Op>,
    pub(in crate::app) menu_scroll: f32,
    pub(in crate::app) menu_reveal: bool,
    pub(super) height: f32,
    pub(super) glide: Option<(f32, Instant)>,
    pub(super) layout: overlay::Layout,
    pub(super) anchor: Option<(WorkerRun, bool, f32)>,
    pub(super) bounds: Rect,
    pub(super) closing: BySection<Vec<Item>>,
    pub(super) sections: BySection<motion::Tween>,
    pub(super) initialized: bool,
    operations: HashMap<Scope, HashMap<NativeId, Option<Operation>>>,
    pub(super) has_copy: bool,
    pub(super) has_stop: bool,
    pub(super) by_id: HashMap<NativeId, usize>,
    pub(super) stopping: Option<ConnectionId>,
    pub(in crate::app) parent: Option<Box<Popup>>,
    pub(super) counts: [usize; STATES.len()],
    pub(super) total: usize,
}

pub(super) struct Entry {
    pub run: WorkerRun,
    pub state: State,
    pub kind: WorkerKind,
    pub active: bool,
    status: WorkerStatus,
    pub stop: bool,
    pub title: String,
    pub command: Option<Arc<str>>,
    pub raw_command: bool,
    pub help: String,
    text: String,
    pub matched: bool,
    pub spans: Vec<Range<usize>>,
    started: Option<i64>,
    ended: Option<i64>,
    indent: usize,
}

pub(super) fn single_line(raw: &str) -> String {
    let mut line = String::new();
    for word in raw.split_whitespace() {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    line
}

fn single_argument(arg: &str) -> bool {
    if arg.len() >= 2 && arg.starts_with(['"', '\'']) && arg.as_bytes().first() == arg.as_bytes().last() {
        !arg[1..arg.len() - 1].contains(['"', '\''])
    } else {
        !arg.is_empty() && !arg.starts_with('-') && !arg.contains(['"', '\'']) && !arg.contains(char::is_whitespace)
    }
}

fn preview(raw: &str) -> String {
    let shown = syntra_core::command_display::describe(raw);
    let mut s = shown.command.trim();
    if let Some(rest) = s.strip_prefix("cd ") {
        if let Some((dir, cmd)) = rest.split_once(" && ").or_else(|| rest.split_once("; ")) {
            if single_argument(dir.trim()) && !dir.contains([';', '|', '&', '$', '<', '>', '\n', '\r', '\x60']) && !cmd.trim().is_empty() {
                s = cmd.trim();
            }
        }
    }
    if !s.contains([';', '|', '&', '$', '<', '>', '\n', '\r', '\x60']) {
        if let Some((exe, arg)) = s.split_once(' ') {
            let base = exe.rsplit(['\\', '/']).next().unwrap_or(exe).to_ascii_lowercase();
            let shell = base.strip_suffix(".exe").unwrap_or(&base);
            let file = match shell {
                "pwsh" | "powershell" => arg.strip_prefix("-File ").or_else(|| arg.strip_prefix("-file ")).map(|a| ("PowerShell", a)),
                "bash" => Some(("Bash", arg)),
                _ => None,
            };
            if let Some((name, file)) = file.filter(|(_, arg)| single_argument(arg)) {
                let file = file.trim_matches(['"', '\'']);
                if !file.contains(['"', '\'']) && (file.ends_with(".ps1") || file.ends_with(".sh")) {
                    return format!("{name} · {}", file.rsplit(['\\', '/']).next().unwrap_or(file));
                }
            }
        }
    }
    if let Some(head) = s.strip_suffix("\n[обрезано]").or_else(|| s.strip_suffix("\n[truncated]")) {
        return format!("{}…", single_line(head));
    }
    single_line(s)
}

fn bounded(s: &str, n: usize) -> String {
    if s.len() <= n {
        s.into()
    } else {
        format!("{}…", &s[..s.floor_char_boundary(n)])
    }
}

fn owner(w: &Worker) -> Scope {
    w.parent.clone().map_or(Scope::Foreground, Scope::Worker)
}

fn index(c: &Chat, l: Lang, ops: &HashMap<Scope, HashMap<NativeId, Option<Operation>>>) -> Vec<Entry> {
    let all = c.workers.all();
    let workers: HashMap<_, _> = all.iter().map(|w| (&w.id, w)).collect();
    let mut paths: Vec<_> = all
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let mut path = vec![&w.id];
            let mut node = w;
            while let Some(parent) = node.parent.as_ref().and_then(|id| workers.get(id)) {
                if path.len() >= 16 {
                    break;
                }
                path.push(&parent.id);
                node = parent;
            }
            path.reverse();
            (i, path, w)
        })
        .collect();
    paths.sort_by(|(ai, a, wa), (bi, b, wb)| {
        let group = |w: &Worker| (w.kind == WorkerKind::Task, w.status != WorkerStatus::Running);
        group(wa).cmp(&group(wb)).then_with(|| if wa.status == WorkerStatus::Running { a.cmp(b) } else { bi.cmp(ai) })
    });
    paths
        .into_iter()
        .map(|(_, path, w)| {
            let op = w.operation.as_ref().and_then(|key| ops.get(&owner(w))?.get(key)?.as_ref());
            let raw = l.pick(if w.title.trim().is_empty() { w.role.as_deref().unwrap_or(w.id.as_str()) } else { &w.title });
            let command = op
                .filter(|o| o.kind == OperationKind::Command)
                .and_then(|o| if o.invocation == Some(Invocation::CommandLine) && !o.input.as_deref().is_some_and(|input| input.starts_with('{')) { o.input.clone() } else { Some(Arc::<str>::from(crate::transcript::operation_input(o, "", l.0))) })
                .filter(|s| !s.trim().is_empty());
            let source = raw.trim();
            let descriptive = source.strip_prefix("Running ").or_else(|| source.strip_prefix("Выполняется ")).filter(|s| !s.trim().is_empty()).unwrap_or(source);
            let title = if w.kind == WorkerKind::Task {
                let cmd = command.as_deref().filter(|cmd| w.title.is_empty() || op.is_some_and(|o| o.title == w.title && o.invocation == Some(Invocation::CommandLine)) || cmd.starts_with(descriptive.trim_end_matches('…')));
                preview(cmd.unwrap_or(descriptive))
            } else {
                single_line(descriptive)
            };
            let title = bounded(&title, 768);
            let mut text = String::new();
            let mut field = |s: &str| {
                if !s.is_empty() {
                    text.push(' ');
                    text.extend(s.chars().flat_map(char::to_lowercase));
                }
            };
            field(w.id.as_str());
            field(&w.title);
            field(&title);
            for s in [&w.role, &w.summary, &w.output_path].into_iter().flatten() {
                field(s);
            }
            if let Some(op) = op {
                field(&op.title);
                if let Some(cwd) = &op.cwd {
                    field(cwd)
                }
                for path in &op.paths {
                    field(path)
                }
            }
            if let Some(cmd) = command.as_deref().filter(|s| *s != w.title) {
                field(cmd)
            }
            let state = State::of(w, c);
            let raw_command = command.is_some();
            let command = command.or_else(|| (w.kind == WorkerKind::Task && !raw.is_empty()).then(|| Arc::from(raw.as_ref())));
            let mut help = String::new();
            for detail in [w.role.as_deref(), w.summary.as_deref(), w.output_path.as_deref()].into_iter().flatten() {
                if !detail.is_empty() && detail != raw && help.len() < 2048 {
                    if !help.is_empty() {
                        help.push('\n');
                    }
                    help.push_str(&bounded(&l.pick(detail), 1024));
                }
            }
            Entry {
                run: WorkerRun { id: w.id.clone(), run: w.run },
                state,
                kind: w.kind,
                status: w.status,
                active: w.status == WorkerStatus::Running,
                stop: w.can_stop,
                title,
                command,
                raw_command,
                help,
                text,
                matched: true,
                spans: vec![],
                started: w.started_ms,
                ended: w.ended_ms,
                indent: match w.kind {
                    WorkerKind::Task => 1,
                    WorkerKind::Agent => (path.len() - 1).min(8),
                },
            }
        })
        .collect()
}

impl List {
    fn load(&mut self, c: &Chat, l: Lang) {
        self.stopping = c.status.connection.filter(|_| c.status.ready.as_ref().is_some_and(|r| r.capabilities.stop_worker));
        let mut previous = std::mem::take(&mut self.operations);
        for w in c.workers.all() {
            if let Some(key) = &w.operation {
                let scope = owner(w);
                let cached = previous.get_mut(&scope).and_then(|ops| ops.remove(key)).flatten();
                self.operations.entry(scope).or_default().entry(key.clone()).or_insert(cached);
            }
        }
        for (scope, ops) in &mut self.operations {
            let Some(stream) = c.streams.get(scope) else { continue };
            if ops.values().all(Option::is_some) {
                continue;
            }
            for block in stream.document.loaded_blocks() {
                let Body::Work(group) = &block.body else { continue };
                for row in &group.operations {
                    if let Some(entry) = ops.get_mut(&row.key) {
                        *entry = Some(row.operation.clone());
                    }
                }
            }
        }
        self.entries = index(c, l, &self.operations);
        self.by_id = self.entries.iter().enumerate().map(|(i, e)| (e.run.id.clone(), i)).collect();

        self.show |= self.entries.len() >= 8;
        self.has_copy = self.entries.iter().any(|e| e.command.is_some());
        self.has_stop |= self.stopping.is_some() && self.entries.iter().any(|e| e.active && e.stop);
    }

    pub(in crate::app) fn invalidate(&mut self, stream: &Scope, block: &syntra_core::transcript::Block) -> bool {
        let Body::Work(group) = &block.body else {
            return false;
        };
        let Some(ops) = self.operations.get_mut(stream) else {
            return false;
        };
        let mut dirty = false;
        for row in &group.operations {
            if let Some(entry) = ops.get_mut(&row.key) {
                if entry.as_ref() != Some(&row.operation) {
                    *entry = None;
                    dirty = true;
                }
            }
        }
        dirty
    }
    pub(in crate::app) fn editing(&self) -> bool {
        self.focus == Some(Op::Search) && self.menu.is_none()
    }
    pub(super) fn expanded(&self, slot: usize) -> bool {
        if self.active() {
            !self.filtered_closed[slot]
        } else {
            self.open[slot].unwrap_or(slot >= KINDS.len())
        }
    }

    pub(super) fn active(&self) -> bool {
        self.kind.is_some() || !self.states.is_empty() || !self.terms.is_empty()
    }
    pub(super) fn toolbar(&self) -> bool {
        self.show || self.active() || self.menu.is_some() || self.focus.is_some()
    }
    pub(super) fn get(&self, id: &NativeId) -> Option<&Entry> {
        self.by_id.get(id).and_then(|&i| self.entries.get(i))
    }
    pub(super) fn refilter(&mut self, query: &str) {
        self.terms = query.split_whitespace().map(|s| s.chars().flat_map(char::to_lowercase).collect()).collect();
        self.counts.fill(0);
        self.total = 0;
        for e in &mut self.entries {
            let found = self.kind.is_none_or(|k| k == e.kind) && self.terms.iter().all(|term| e.text.contains(term));
            if found {
                self.counts[e.state as usize] += 1;
                self.total += 1;
            }
            e.matched = found && (self.states.is_empty() || self.states.contains(&e.state));
            e.spans.clear();
            if e.matched && !self.terms.is_empty() {
                let lower: String = e.title.chars().flat_map(char::to_lowercase).collect();
                if lower.len() == e.title.len() {
                    for term in &self.terms {
                        for (i, s) in lower.match_indices(term) {
                            if e.spans.len() >= 12 {
                                break;
                            }
                            if e.title.get(i..i + s.len()).is_some() {
                                e.spans.push(i..i + s.len());
                            }
                        }
                    }
                }
            }
        }
    }

    pub(in crate::app) fn rows(&self, id: SessionId, l: Lang) -> Vec<Item> {
        let mut rows = Vec::new();
        for kind in KINDS {
            let agents = kind == WorkerKind::Agent;
            for active in [true, false] {
                let group = || self.entries.iter().filter(|e| e.kind == kind && e.active == active);
                let total = group().count();
                let filtered = || group().filter(|e| e.matched);
                let n = filtered().count();
                if n == 0 {
                    continue;
                }
                let name = match (agents, active, l.0) {
                    (true, true, _) => l.t(L::Agents),
                    (false, true, _) => l.t(L::Background),
                    (true, false, true) => "Завершённые агенты",
                    (true, false, false) => "Finished agents",
                    (false, false, true) => "Завершённые задачи",
                    (false, false, false) => "Finished tasks",
                };
                let header = if self.active() { format!("{name} · {n} {} {total}", if l.0 { "из" } else { "of" }) } else { format!("{name} · {n}") };
                let slot = section_index(kind, active);
                rows.push(Item::new(header, A::WorkerControl(Op::Fold { kind, active })));
                if let Some(conn) = self.stopping.filter(|_| active && filtered().all(|e| e.stop)) {
                    let action = A::Open(Panel::Confirm(id, conn, kind, filtered().map(|e| e.run.clone()).collect()));
                    let label = if self.active() { format!("{} ({n})", if l.0 { "Остановить найденные" } else { "Stop matching" }) } else { l.t(if agents { L::StopAgents } else { L::StopTasks }).into() };
                    rows.push(Item::new(label, action).decor(Decor::Stop));
                }
                if !self.expanded(slot) {
                    continue;
                }
                for e in filtered() {
                    let stop = self.stopping.filter(|_| active && e.stop);
                    let status = e.state.label(l);
                    let mut item = Item::new(&e.title, A::Stream(id, Some(e.run.id.clone()))).value(status).decor(Decor::Worker { state: e.status, started: e.started, ended: e.ended });
                    item.detail = e.help.clone();

                    item.indent = e.indent;
                    rows.push(item);
                    if let Some(conn) = stop {
                        rows.push(Item::new(format!("{} · {}", l.t(L::Stop), e.title), A::StopGroup(id, conn, kind, vec![e.run.clone()])).decor(Decor::Stop));
                    }
                }
            }
        }
        rows
    }
}

impl App {
    pub(in crate::app) fn index_workers(&self, p: &mut Popup) {
        let Panel::Workers(id, expanded) = p.kind else { return };
        let Some(c) = self.chats.get(&id) else { return };
        let list = &mut p.worker_list;
        if !list.explicit {
            if let Some(kind) = expanded {
                list.open[section_index(kind, false)] = Some(true)
            }
        }
        list.load(c, self.lang());
        list.refilter(&p.editor.draft.text);
    }

    #[cfg(test)]
    pub(in crate::app) fn workers(&self, id: SessionId, expanded: Option<WorkerKind>) -> Vec<Item> {
        let mut list = List::default();
        if let Some(c) = self.chats.get(&id) {
            list.load(c, self.lang());
        }
        if let Some(k) = expanded {
            list.open[section_index(k, false)] = Some(true);
        }
        list.rows(id, self.lang())
    }
}
