use super::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Filter {
    Project,
    Target,
    Status,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Status {
    Answer,
    Running,
    Failed,
    Finished,
    Quiet,
}

impl Status {
    fn of(chat: &Chat) -> Self {
        match chat.mark() {
            Some(attention::Mark::Answer) => Self::Answer,
            Some(attention::Mark::Failed) => Self::Failed,
            Some(attention::Mark::Finished) => Self::Finished,
            None if chat.work_activity() == Activity::Running => Self::Running,
            None => Self::Quiet,
        }
    }

    fn label(self, l: Lang) -> &'static str {
        match self {
            Self::Answer => l.t(L::NeedsReply),
            Self::Failed => l.t(L::ChatFailed),
            Self::Finished => l.t(L::ChatFinished),
            Self::Running => l.t(L::Running),
            Self::Quiet if l.0 => "Без активности",
            Self::Quiet => "Idle",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(super) enum Choice {
    Open(Option<Filter>),
    Project(Option<ProjectId>),
    Target(Option<Target>),
    Status(Option<Status>),
    Reset,
}

#[derive(Default)]
pub(super) struct Filters {
    pub(super) open: Option<Filter>,
    project: Option<ProjectId>,
    target: Option<Target>,
    status: Option<Status>,
}

fn option(name: impl Into<String>, choice: Choice, selected: bool) -> Item {
    let mut row = Item::new(name, Action::Filter(choice));
    row.checked = Some(selected);
    row
}

impl Filters {
    pub(super) fn active(&self) -> bool {
        self.project.is_some() || self.target.is_some() || self.status.is_some()
    }

    pub(super) fn matches(&self, c: &Chat) -> bool {
        c.persisted && self.project.is_none_or(|project| c.meta.project == project) && self.target.as_ref().is_none_or(|target| c.meta.root.target == *target) && self.status.is_none_or(|status| Status::of(c) == status)
    }

    pub(super) fn shortcut(&self, key: Key, mods: Mods) -> Option<Choice> {
        if key == Key::Escape && self.open.is_some() {
            return Some(Choice::Open(None));
        }
        if !mods.alt || mods.ctrl || mods.shift {
            return None;
        }
        Some(match key {
            Key::Char('1') => Choice::Open(Some(Filter::Project)),
            Key::Char('2') => Choice::Open(Some(Filter::Target)),
            Key::Char('3') => Choice::Open(Some(Filter::Status)),
            Key::Char('0') => Choice::Reset,
            _ => return None,
        })
    }

    pub(super) fn options(&self, app: &App) -> Option<Vec<Item>> {
        let l = app.lang();
        let mut rows = Vec::new();
        match self.open? {
            Filter::Project => {
                rows.push(option(if l.0 { "Все проекты" } else { "All projects" }, Choice::Project(None), self.project.is_none()));
                for p in &app.projects {
                    rows.push(option(app.project_label(p), Choice::Project(Some(p.id)), self.project == Some(p.id)));
                }
            }
            Filter::Target => {
                rows.push(option(if l.0 { "Все среды" } else { "All targets" }, Choice::Target(None), self.target.is_none()));
                let mut targets = HashSet::new();
                let mut sorted = Vec::new();
                for t in app.targets.iter().chain(app.chats.values().filter(|c| c.persisted).map(|c| &c.meta.root.target)) {
                    if targets.insert(t) {
                        let registration = match t {
                            Target::Local => "",
                            Target::Wsl(w) => &w.registration,
                        };
                        sorted.push((l.target(t), registration, t));
                    }
                }
                sorted.sort_unstable_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
                for group in sorted.chunk_by(|a, b| a.0 == b.0) {
                    for (name, registration, t) in group {
                        let mut row = option(name, Choice::Target(Some((*t).clone())), self.target.as_ref() == Some(*t));
                        if group.len() > 1 {
                            row = row.value(registration).help(format!("{name} · {registration}"));
                        }
                        rows.push(row);
                    }
                }
            }
            Filter::Status => {
                rows.push(option(if l.0 { "Все состояния" } else { "All statuses" }, Choice::Status(None), self.status.is_none()));
                for status in [Status::Answer, Status::Failed, Status::Finished, Status::Running, Status::Quiet] {
                    rows.push(option(status.label(l), Choice::Status(Some(status)), self.status == Some(status)));
                }
            }
        }
        Some(rows)
    }

    pub(super) fn draw<B: TextBackend>(&self, ui: &mut Ui<'_, B>, sf: &mut Surface, projects: &[Project], area: Rect) {
        let k = ui.scale;
        let l = Lang(ui.russian);
        let p = ui.palette;
        let reset = ui.say("Reset", "Сбросить");
        let compact = area.w < 360. * k;
        let reset_width = if compact { 30. * k } else { (ui.measure(reset, Style::Control) + 18. * k).min(area.w * 0.23) };
        let slot = (area.w - reset_width) / 3.;
        let target = self.target.as_ref().map(|t| l.target(t));
        let project = self.project.and_then(|id| projects.iter().find(|p| p.id == id)).map(|p| p.name.as_str());
        let controls = [(Filter::Project, l.t(L::Project), project), (Filter::Target, l.t(L::Target), target.as_deref()), (Filter::Status, ui.say("Status", "Статус"), self.status.map(|s| s.label(l)))];
        for (index, (filter, title, value)) in controls.into_iter().enumerate() {
            let r = Rect::new(area.x + slot * index as f32, area.y, slot - 4. * k, area.h);
            let name = value.unwrap_or(title);
            let selected = self.open == Some(filter);
            if selected || ui.hovered(r) || value.is_some() {
                ui.gfx.dl.round_rect(r, if selected || ui.hovered(r) { p.hover } else { p.selected }, 6. * k);
            }
            ui.label(Rect::new(r.x + 7. * k, r.y, (r.w - 24. * k).max(0.), r.h), name, Style::Control, if value.is_some() { p.text } else { p.secondary });
            let action = Action::Filter(Choice::Open(Some(filter)));
            let angle = sf.disclosures.angle(ui, &action, if selected { 90. } else { 0. });
            ui.gfx.dl.chevron((r.right() - 10. * k, r.y + r.h * 0.5), 7. * k, angle, 1.3 * k, p.secondary);
            if let Some(node) = sf.put(r, action, Role::Button, title) {
                node.expanded = Some(selected);
                node.value = value.map(str::to_owned);
                node.show_help = true;
                node.help = Some(format!("{name} · Alt+{}", index + 1));
            }
        }
        let clear = Rect::new(area.right() - reset_width, area.y, reset_width, area.h);
        sf.button(ui, clear, if self.active() || self.open.is_some() { Action::Filter(Choice::Reset) } else { Action::Disabled }, reset, if compact { "×" } else { reset });
    }
}

impl App {
    pub(super) fn palette_filter(&mut self, choice: Choice) {
        let Some(mut pop) = self.popup.take() else { return };
        if pop.kind == Panel::Palette {
            let f = &mut pop.filters;
            let open = f.open.take();
            match choice {
                Choice::Open(next) if next != open => f.open = next,
                Choice::Open(_) => {}
                Choice::Project(project) => f.project = project,
                Choice::Target(target) => f.target = target,
                Choice::Status(status) => f.status = status,
                Choice::Reset => *f = Filters::default(),
            }
            pop.entries = self.entries(&pop);
            pop.selected = pop.entries.iter().position(|row| row.checked == Some(true)).unwrap_or_default();
            pop.scroll.jump(0.);
            pop.reveal = true;
        }
        self.popup = Some(pop);
    }
}
