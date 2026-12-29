use super::*;

const PAGE_SIZE: usize = 46;

impl App {
    pub(in crate::app) fn all_workers(&self, finished: bool, page: usize) -> Vec<Item> {
        let l = self.lang();
        let include = |c: &Chat| !finished && (c.work_activity() != Activity::Quiet || c.notice.mark() == Some(attention::Mark::Finished));
        let mut owners: Vec<_> = self.chats.values().filter(|c| c.persisted && (include(c) || !c.workers.all().is_empty())).collect();
        let order: HashMap<_, _> = self.projects.iter().map(|p| (p.id, p.order)).collect();
        owners.sort_unstable_by_key(|c| (order.get(&c.meta.project), c.meta.project, c.meta.id));
        let mut counts = [0usize; 2];
        for w in owners.iter().flat_map(|c| c.workers.all()) {
            counts[usize::from(w.status != WorkerStatus::Running)] += 1;
        }
        let running = owners.iter().filter(|c| c.work_activity() != Activity::Quiet).count();
        let unread = owners.iter().filter(|c| c.work_activity() == Activity::Quiet && c.notice.mark() == Some(attention::Mark::Finished)).count();
        let agents = owners.iter().flat_map(|c| c.workers.running(WorkerKind::Agent)).count();
        let tasks = counts[0].saturating_sub(agents);
        let total = if finished { counts[1] } else { counts[0] + running + unread };
        let pages = total.div_ceil(PAGE_SIZE).max(1);
        let page = page.min(pages - 1);
        let select = |finished, page| A::Open(Panel::AllWorkers { finished, page });
        let mut rows = vec![];
        if !finished && total > 0 {
            let summary = if l.0 { format!("Чаты {running} · Непрочитанные {unread} · Агенты {agents} · Задачи {tasks}") } else { format!("Running chats {running} · Unread {unread} · Agents {agents} · Tasks {tasks}") };
            rows.push(Item::new(summary, A::Disabled));
            if !self.navigation.working.is_empty() {
                rows.push(Item::new(if l.0 { "Все чаты раздела «В работе»" } else { "All chats in Working" }, A::Open(Panel::Working(0))).value(&self.navigation.working.len().to_string()));
            }
        }
        if finished || counts[1] > 0 {
            let label = match (finished, l.0) {
                (true, true) => "Показать активных",
                (true, false) => "Show running",
                (false, true) => "Показать завершённые",
                (false, false) => "Show finished",
            };
            rows.push(Item::new(label, select(!finished, 0)).value(&counts[usize::from(!finished)].to_string()));
        }
        if total == 0 {
            let empty = match (finished, l.0) {
                (false, true) => "Нет активных чатов, непрочитанных результатов, агентов и задач",
                (false, false) => "No active chats, unread results, agents or tasks",
                (true, true) => "Нет завершённых агентов и задач",
                (true, false) => "No finished agents or tasks",
            };
            rows.push(Item::new(empty, A::Disabled));
            return rows;
        }
        if page > 0 {
            rows.push(Item::new(if l.0 { "Предыдущая страница" } else { "Previous page" }, select(finished, page - 1)).value(&format!("{page} / {pages}")));
        }
        let mut project = None;
        let mut owner = None;
        let entries = owners.iter().flat_map(|&c| include(c).then_some((c, None)).into_iter().chain(c.workers.all().iter().enumerate().filter(move |(_, w)| (w.status != WorkerStatus::Running) == finished).map(move |worker| (c, Some(worker)))));
        for (c, worker) in entries.skip(page * PAGE_SIZE).take(PAGE_SIZE) {
            let id = c.meta.id;
            if project != Some(c.meta.project) {
                project = Some(c.meta.project);
                let name = self.projects.iter().find(|p| p.id == c.meta.project).map_or_else(|| self.working_location(c), |p| self.project_label(p));
                rows.push(Item::new(name, A::Disabled).decor(Decor::Heading));
            }
            if owner != Some(id) {
                owner = Some(id);
                let target = l.target(&c.meta.root.target);
                let provider = c.meta.provider.label();
                let state = if include(c) { format!("{} · ", l.t(c.work_state())) } else { String::new() };
                rows.push(Item::new(c.title(l), A::Working(id)).value(&format!("{state}{provider} · {target}")));
            }
            let Some((index, w)) = worker else { continue };
            let kind = match (w.kind, l.0) {
                (WorkerKind::Agent, true) => "Агент",
                (WorkerKind::Agent, false) => "Agent",
                (WorkerKind::Task, true) => "Задача",
                (WorkerKind::Task, false) => "Task",
            };
            let title = l.pick(if w.title.is_empty() { w.role.as_deref().unwrap_or(w.id.as_str()) } else { &w.title });
            let mut name = format!("{kind} · {}", list::single_line(&title));
            if c.workers.all().iter().any(|other| other.kind == w.kind && other.id != w.id && other.title == w.title) {
                name.push_str(&format!("  #{}", index + 1));
            }
            let run = WorkerRun { id: w.id.clone(), run: w.run };
            let state = status(l, w.status);
            let stop = c.status.connection.filter(|_| !finished && w.can_stop && c.status.link == Link::Ready && c.status.ready.as_ref().is_some_and(|r| r.capabilities.stop_worker));
            let mut help = format!("{name} · {state}\n{} · {}", c.title(l), self.working_location(c));
            if !finished && stop.is_none() {
                help.push('\n');
                help.push_str(l.t(L::Unsupported));
            }
            let mut item = Item::new(&name, A::InspectWorker(id, run.clone())).value(state).help(help).decor(Decor::Worker { state: w.status, started: w.started_ms, ended: w.ended_ms });
            item.indent = 1 + usize::from(w.parent.is_some());
            rows.push(item);
            if let Some(conn) = stop {
                rows.push(Item::new(format!("{} · {name} · {}", l.t(L::Stop), c.title(l)), A::StopGroup(id, conn, w.kind, vec![run])).decor(Decor::Stop));
            }
        }
        if page + 1 < pages {
            rows.push(Item::new(if l.0 { "Следующая страница" } else { "Next page" }, select(finished, page + 1)).value(&format!("{} / {pages}", page + 2)));
        }
        rows
    }
}
