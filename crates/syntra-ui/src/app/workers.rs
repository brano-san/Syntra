use super::*;
use Action as A;

pub(super) fn activity<B: TextBackend>(ui: &mut Ui<'_, B>, surface: &mut Surface, c: &Chat, r: Rect) -> f32 {
    let k = ui.scale;
    let p = ui.palette;
    let l = Lang(ui.russian);
    if c.workers.all().is_empty() && c.scope == Scope::Foreground {
        return r.bottom();
    }
    let id = c.meta.id;
    let active = c.workers.active();
    let a = l.count(WorkerKind::Agent, active.agents);
    let t = l.count(WorkerKind::Task, active.tasks);
    let name = format!("{a} · {t}");
    let label = match active.indicator() {
        Some(Indicator::Agents(_)) => &a,
        Some(Indicator::Tasks(_)) => &t,
        None => l.t(L::Finished),
    };
    let compact = r.h < 100. * k;
    let h = if compact { 22. } else { 26. } * k;
    let y = r.bottom() - h - if compact { 2. } else { 4. } * k;
    let width = (ui.measure(label, Style::Control) + 44. * k).min(r.w * if c.scope == Scope::Foreground { 1. } else { 0.50 });
    let button = Rect::new(r.x, y, width, h);
    ui.gfx.dl.round_rect(button, if ui.hovered(button) { p.pressed } else { p.input }, h / 2.);
    let dot = Rect::new(button.x + 9. * k, y + h / 2. - 4. * k, 8. * k, 8. * k);
    if active.indicator().is_some() {
        ui.gfx.dl.circle(dot, p.green)
    } else {
        ui.gfx.dl.ring(dot, p.decoration, 1.3 * k)
    }
    ui.label(Rect::new(button.x + 22. * k, y, width - 42. * k, h), label, Style::Control, p.text);
    ui.gfx.dl.chevron((button.right() - 12. * k, y + h / 2.), 7. * k, -90., 1.2 * k, p.secondary);
    if let Some(node) = surface.put(button, A::Open(Panel::Workers(id, None)), Role::Button, &name) {
        node.help = Some(name)
    }
    let Scope::Worker(worker) = &c.scope else { return y };
    let back = l.t(L::Main);
    let bw = (ui.measure(back, Style::Control) + 14. * k).min(r.w - width);
    let back = Rect::new(r.right() - bw, y, bw, h);
    surface.button(ui, back, A::Stream(id, None), l.t(L::Main), l.t(L::Main));
    let Some(w) = c.workers.get(worker) else { return y };
    let title = l.pick(&w.title);
    let current = format!("{title} · {}", status(l, w.status));
    let space = back.x - button.right() - 12. * k;
    let mut above = y;
    let area = if space > 100. * k {
        Rect::new(button.right() + 6. * k, y, space, h)
    } else {
        above -= h;
        Rect::new(r.x, above, r.w, h)
    };
    ui.label(area, &current, Style::Control, p.text);
    surface.put(area, A::Disabled, Role::Heading, &current);
    if let Some(summary) = w.summary.as_ref().filter(|s| !s.trim().is_empty()) {
        let line = ui.line_height(Style::Control);
        let area = Rect::new(r.x, above - line, r.w, line);
        let summary = l.pick(summary);
        ui.label(area, &summary, Style::Control, if w.status == WorkerStatus::Failed { p.red } else { p.secondary });
        surface.put(area, A::Disabled, Role::Text, &summary);
        above = area.y
    }
    above
}

fn status(l: Lang, state: WorkerStatus) -> &'static str {
    match state {
        WorkerStatus::Running => l.t(L::Running),
        WorkerStatus::Idle => l.t(L::WorkerIdle),
        WorkerStatus::Failed => l.t(L::Failed),
        WorkerStatus::Stopped => l.t(L::Stopped),
        WorkerStatus::Lost => l.t(L::Lost),
        WorkerStatus::Completed if l.0 => "Завершено",
        WorkerStatus::Completed => l.t(L::Finished),
    }
}

fn command<'a>(c: &'a Chat, w: &Worker) -> Option<&'a str> {
    let key = w.operation.as_ref()?;
    let doc = &c.streams.get(&Scope::Foreground)?.document;
    (0..doc.len()).rev().take(128).find_map(|index| {
        let Body::Work(group) = &doc.block(BlockId(index as u32))?.body else { return None };
        group.operations.iter().find(|op| &op.key == key && op.operation.kind == OperationKind::Command).map(|op| op.operation.title.as_str())
    })
}

impl App {
    pub(super) fn workers(&self, id: SessionId, expanded: Option<WorkerKind>) -> Vec<Item> {
        let mut rows = vec![];
        let Some(c) = self.chats.get(&id) else { return rows };
        let l = self.lang();
        for kind in [WorkerKind::Agent, WorkerKind::Task] {
            let agents = kind == WorkerKind::Agent;
            let mut active: Vec<_> = c.workers.running(kind).collect();
            let finished = c.workers.finished(kind).count();
            if active.is_empty() && finished == 0 {
                continue;
            }
            let header = format!("{} · {}", l.t(if agents { L::Agents } else { L::Background }), active.len());
            let can_stop = c.status.connection.filter(|_| c.status.ready.as_ref().is_some_and(|r| r.capabilities.stop_worker));
            let stop = can_stop.filter(|_| active.iter().all(|w| w.can_stop));
            if !active.is_empty() {
                let action = stop.map_or(A::Disabled, |conn| {
                    let runs = active.iter().map(|w| WorkerRun { id: w.id.clone(), run: w.run }).collect();
                    A::Open(Panel::Confirm(id, conn, kind, runs))
                });
                rows.push(Item::new(l.t(if agents { L::StopAgents } else { L::StopTasks }), action).help(if stop.is_none() { l.t(L::Unsupported) } else { "" }).decor(Decor::Header(header)));
            }
            active.sort_by_cached_key(|w| {
                let mut path = vec![w.id.clone()];
                let mut node = *w;
                while let Some(parent) = node.parent.as_ref().and_then(|id| c.workers.get(id)) {
                    if path.len() >= 16 {
                        break;
                    }
                    path.push(parent.id.clone());
                    node = parent
                }
                path.reverse();
                path
            });
            let worker = |rows: &mut Vec<Item>, w: &Worker| {
                let mut title = l.pick(if w.title.is_empty() { w.role.as_deref().unwrap_or(w.id.as_str()) } else { &w.title }).into_owned();
                if let Some(cmd) = command(c, w).filter(|cmd| !cmd.is_empty() && *cmd != title) {
                    title.push_str(" · ");
                    title.push_str(&l.pick(cmd))
                }
                let running = w.status == WorkerStatus::Running;
                let stop = can_stop.filter(|_| running && w.can_stop);
                let status = status(l, w.status);
                let mut help = format!("{title} · {status}");
                for detail in [&w.role, &w.summary, &w.output_path].into_iter().flatten().filter(|s| !s.is_empty()) {
                    help.push('\n');
                    help.push_str(&l.pick(detail))
                }
                if running && stop.is_none() {
                    help.push('\n');
                    help.push_str(l.t(L::Unsupported))
                }
                let mut item = Item::new(&title, A::Stream(id, Some(w.id.clone()))).help(help).value(status).decor(Decor::Worker { state: w.status, started: w.started_ms, ended: w.ended_ms, stop: stop.is_some() });
                item.indent = c.workers.depth(&w.id).min(8);
                rows.push(item);
                if let Some(conn) = stop {
                    rows.push(Item::new(format!("{} · {title}", l.t(L::Stop)), A::StopGroup(id, conn, kind, vec![WorkerRun { id: w.id.clone(), run: w.run }])).decor(Decor::Stop))
                }
            };
            for w in active {
                worker(&mut rows, w)
            }
            if finished > 0 {
                let open = expanded == Some(kind);
                let label = match (agents, l.0) {
                    (true, true) => "Завершённые агенты",
                    (false, true) => "Завершённые задачи",
                    (true, false) => "Finished agents",
                    (false, false) => "Finished tasks",
                };
                rows.push(Item::new(format!("{label} · {finished}"), A::Open(Panel::Workers(id, (!open).then_some(kind)))));
                if open {
                    for w in c.workers.finished(kind) {
                        worker(&mut rows, w)
                    }
                }
            }
        }
        rows
    }
}
