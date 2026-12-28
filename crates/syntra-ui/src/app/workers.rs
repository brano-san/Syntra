use super::*;
use Action as A;
mod overlay;
mod projects;

pub(super) fn trace(c: &Chat, stage: &'static str, scope: &Scope, revision: u64) {
    if let Scope::Worker(child) = scope {
        syntra_gfx::diagnostics::worker(stage, c.meta.provider.label(), &c.meta.root.target, c.meta.id.0, c.status.turn.as_ref().map(|t| t.id.as_str()), child.as_str(), revision);
    }
}

pub(super) fn read_history(c: &mut Chat, enabled: bool, out: &mut Vec<Effect>) {
    let Scope::Worker(id) = &c.scope else { return };
    let Some(connection) = c.status.connection.filter(|_| enabled && c.meta.provider == ProviderKind::Codex && c.status.link == Link::Ready) else { return };
    let Some(w) = c.workers.get(id).filter(|w| w.kind == WorkerKind::Agent) else { return };
    if history(c, w) == Some(WorkerHistory::Loading) {
        return;
    }
    let Some(s) = c.streams.get_mut(&c.scope) else { return };
    let key = (connection, w.run, w.status);
    if s.history_request != Some(key) {
        s.history_request = Some(key);
        trace(c, "provider_read", &c.scope, c.revision);
        let worker = WorkerRun { id: id.clone(), run: w.run };
        out.push(Effect::Agent(CommandEnvelope { session: c.meta.id, connection, command: AgentCommand::ReadWorker { worker } }));
    }
}

fn history(c: &Chat, w: &Worker) -> Option<WorkerHistory> {
    c.status.worker_history.get(&w.id).filter(|(run, _)| *run == w.run).map(|(_, state)| *state)
}

fn details<B: TextBackend>(ui: &mut Ui<'_, B>, c: &Chat, w: &Worker, offset: i64) -> String {
    let l = Lang(ui.russian);
    let Some(s) = c.current() else { return ui.say("History unavailable", "История недоступна").into() };
    let doc = &s.document;
    let last = doc.len().checked_sub(1).and_then(|i| doc.block(BlockId(i as u32)));
    let output = doc.len() > 1 || doc.metas().first().is_some_and(|meta| meta.kind != syntra_core::transcript::BlockKind::User);
    let running = w.status == WorkerStatus::Running;
    let mut parts = vec![status(l, w.status).to_owned()];
    if let Some((start, end)) = w.started_ms.zip(w.ended_ms.or_else(|| running.then_some(ui.now_ms))).filter(|(start, end)| *start > 0 && start <= end) {
        let ms = end - start;
        if running {
            ui.wake_in(Duration::from_millis((1000 - ms % 1000) as u64));
        }
        parts.push(crate::duration::elapsed(ms as u64, ui.russian));
    }
    let label = if s.loading {
        ""
    } else {
        match history(c, w) {
            Some(WorkerHistory::Failed) => ui.say("Could not load history", "Не удалось загрузить историю"),
            Some(WorkerHistory::Unavailable) if !output => ui.say("Only status is available", "Доступен только статус"),
            Some(WorkerHistory::Partial) => ui.say("Recent history only", "Только последние события"),
            Some(WorkerHistory::Loading) if !output => ui.say("Loading history…", "Загружаю историю…"),
            _ if output || w.summary.is_some() => "",
            _ if c.status.link == Link::Connecting => ui.say("Connecting…", "Подключение…"),
            _ if w.status == WorkerStatus::Lost => ui.say("History unavailable", "История недоступна"),
            _ if !running => ui.say("No text returned", "Нет текстового ответа"),
            _ if w.kind == WorkerKind::Task && w.operation.is_none() => ui.say("Only status is available", "Доступен только статус"),
            _ => ui.say("No output yet", "Пока нет вывода"),
        }
    };
    if !label.is_empty() {
        parts.push(label.to_owned());
    }
    if let Some(at) = w.ended_ms.or_else(|| last.map(|b| b.at_ms)).or(w.started_ms).filter(|t| *t > 0) {
        let minutes = at.saturating_add(offset).div_euclid(60000).rem_euclid(1440);
        parts.push(format!("{} {:02}:{:02}", ui.say("Last activity", "Активность"), minutes / 60, minutes % 60));
    }
    parts.join(" · ")
}

pub(super) fn inspector<B: TextBackend>(ui: &mut Ui<'_, B>, surface: &mut Surface, c: &Chat, r: Rect, input: Rect, offset: i64) -> f32 {
    let k = ui.scale;
    let p = ui.palette;
    let l = Lang(ui.russian);
    let id = c.meta.id;
    let Scope::Worker(worker) = &c.scope else { return r.y };
    let w = c.workers.get(worker);
    let title = w.map(|w| l.pick(&w.title)).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| l.t(L::Workers).into());
    let back = l.t(L::Main);
    let label = if r.w < 360. * k { ui.say("Back", "Назад") } else { back };
    let width = (ui.measure(label, Style::Control) + 32. * k).min(r.w * 0.48);
    let b = Rect::new(r.x, r.y + 4. * k, width, 30. * k);
    ui.gfx.dl.chevron((b.x + 8. * k, b.y + b.h / 2.), 7. * k, 180., 1.4 * k, p.secondary);
    surface.button(ui, b, A::Stream(id, None), back, label);
    let heading = Rect::new(b.right() + 6. * k, b.y, (r.w - b.w - 6. * k).max(0.), b.h);
    ui.label(heading, &title, Style::Control, p.text);
    surface.put(heading, A::Disabled, Role::Heading, &title);
    let mut y = b.bottom() + 4. * k;
    let status = w.map(|w| details(ui, c, w, offset)).unwrap_or_else(|| ui.say("History unavailable", "История недоступна").to_owned());
    let line = ui.line_height(Style::Control);
    let (first, rest) = paint::wrap_line(ui, &status, r.w, Style::Control);
    let two = !rest.is_empty() && input.y - y > 110. * k;
    let rect = Rect::new(r.x, y, r.w, line);
    ui.label(rect, first, Style::Control, p.secondary);
    if two {
        y += line;
        ui.label(Rect::new(r.x, y, r.w, line), rest, Style::Control, p.secondary);
    }
    surface.put(Rect::new(r.x, rect.y, r.w, y + line - rect.y), A::Disabled, Role::Status, &status);
    y += line + 8. * k;
    let mut right = input.right();
    if let Some(w) = w {
        let current = WorkerRun { id: w.id.clone(), run: w.run };
        if let Some(connection) = c.status.connection {
            let stop = w.status == WorkerStatus::Running && w.can_stop && c.status.ready.as_ref().is_some_and(|r| r.capabilities.stop_worker);
            let retry = matches!(history(c, w), Some(WorkerHistory::Failed));
            for (show, label, action) in [(stop, l.t(L::Stop), A::StopVisible(id, connection, w.kind, current.clone())), (retry, ui.say("Retry", "Повторить"), A::ReadVisible(id, connection, current))] {
                if show {
                    let width = (ui.measure(label, Style::Control) + 16. * k).min(input.w * 0.38);
                    right -= width;
                    let button = Rect::new(right, input.y + 3. * k, width, input.h - 6. * k);
                    let stopping = matches!(action, A::StopVisible(..));
                    surface.button(ui, button, action, &format!("{label} · {title}"), label);
                    if stopping {
                        if let Some(node) = surface.tree.nodes.last_mut() {
                            node.help = Some(format!("{} · {title}", ui.say("Stop only this worker", "Остановить только этого исполнителя")));
                        }
                    }
                    right -= 6. * k;
                }
            }
        }
        let empty = c.current().is_some_and(|s| !s.loading && s.document.is_empty());
        let assignment = command(c, w).unwrap_or(&title);
        let summary = w.summary.as_deref().filter(|text| !text.trim().is_empty());
        if empty && input.y - y > 60. * k {
            let prompt = format!("{} · {}", ui.say("Assignment", "Задание"), l.pick(assignment));
            let area = Rect::new(r.x, y, r.w, ui.line_height(Style::Prose));
            ui.label(area, &prompt, Style::Prose, p.text);
            surface.put(area, A::Disabled, Role::Text, &prompt);
            y = area.bottom() + 6. * k;
        }
        let last = c.current().and_then(|s| s.document.block(BlockId(s.document.len().checked_sub(1)? as u32)));
        let duplicate = |summary: &str| last.is_some_and(|b| matches!(&b.body, Body::Assistant { text, .. } if text.trim() == summary.trim()));
        if let Some(text) = summary.filter(|s| !duplicate(s) && input.y - y > line * 2.) {
            let text = l.pick(text);
            let start = y;
            let mut rest = text.as_ref();
            for _ in 0..3 {
                if rest.is_empty() || input.y - y < line * 2. {
                    break;
                }
                let (line_text, remaining) = paint::wrap_line(ui, rest, r.w, Style::Control);
                ui.label(Rect::new(r.x, y, r.w, line), line_text, Style::Control, if w.status == WorkerStatus::Failed { p.red } else { p.text });
                y += line;
                rest = remaining;
            }
            if let Some(node) = surface.put(Rect::new(r.x, start, r.w, y - start), A::Disabled, Role::Text, &text) {
                node.help = Some(text.into_owned());
            }
        }
    }
    let readonly = ui.say("Read only", "Только чтение");
    let area = Rect::new(input.x, input.y, (right - input.x).max(0.), input.h);
    ui.gfx.dl.round_rect(Rect::new(input.x, input.y, input.w, k), p.track, 0.);
    ui.label(area, readonly, Style::Control, p.secondary);
    surface.put(area, A::Disabled, Role::Text, readonly);
    y
}

fn status(l: Lang, state: WorkerStatus) -> &'static str {
    match state {
        WorkerStatus::Running => l.t(L::Running),
        WorkerStatus::Idle => l.t(L::WorkerIdle),
        WorkerStatus::Failed => l.t(L::ChatFailed),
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
                let stop_label = if stop.is_some() { l.t(if agents { L::StopAgents } else { L::StopTasks }) } else { "" };
                rows.push(Item::new(stop_label, action).decor(Decor::Header(header)));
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
                let mut item = Item::new(&title, A::Stream(id, Some(w.id.clone()))).help(help).value(status).decor(Decor::Worker { state: w.status, started: w.started_ms, ended: w.ended_ms });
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
