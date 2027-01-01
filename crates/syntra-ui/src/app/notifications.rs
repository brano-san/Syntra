use super::*;
use syntra_core::failure::FailureKind;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Destination {
    pub session: SessionId,
    pub project: ProjectId,
    pub block: Option<BlockId>,
}

#[derive(Debug)]
pub struct Alert {
    pub destination: Option<Destination>,
    pub title: String,
    pub body: String,
    pub sound: bool,
    pub quiet: bool,
}

#[derive(Debug)]
pub enum Request {
    Probe,
    Settings,
    Show(Alert),
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    #[default]
    Unknown,
    Available,
    Denied,
    Quiet,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScopeId {
    Project(ProjectId),
    Chat(SessionId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Period {
    Hour,
    Eight,
    Tomorrow,
    Always,
    Off,
}

impl Period {
    fn deadline(self, now: i64, offset: i64) -> i64 {
        const HOUR: i64 = 3_600_000;
        const DAY: i64 = 24 * HOUR;
        match self {
            Self::Hour => now + HOUR,
            Self::Eight => now + 8 * HOUR,
            Self::Tomorrow => now + (DAY - (now + offset).rem_euclid(DAY)),
            Self::Always => i64::MAX,
            Self::Off => 0,
        }
    }
}

#[derive(PartialEq, Eq)]
enum Key {
    Limit(NativeId, LimitPhase),
    Turn(Option<ConnectionId>, NativeId),
    Request(ApprovalId),
    Question(Option<ConnectionId>, BlockId),
    Delivery(NativeId),
    Lost(Option<ConnectionId>),
    Worker(NativeId, u32),
}

enum Kind {
    Limit(String),
    Reply(u64),
    Question,
    Permission,
    Failure,
    Quota,
    Lost,
    Task,
    Agent,
}

#[derive(Default)]
pub(super) struct Progress {
    through: u64,
    deferred: Option<(BlockId, u64)>,
}

fn final_reply(before: &SessionStatus, after: &SessionStatus, batch: &Batch) -> Option<(BlockId, u64)> {
    if after.turn.is_some() || after.finished_turns <= before.finished_turns || after.last_outcome != Some(TurnOutcome::Completed) || before.turn.as_ref().is_some_and(|t| t.interrupting) {
        return None;
    }
    let id = after.last_finished_turn.as_ref()?;
    let turn = batch.changes.iter().find_map(|ch| match ch {
        Change::Turn(t) if &t.turn == id && t.completed => Some(t),
        _ => None,
    })?;
    batch.changes.iter().rev().find_map(|ch| {
        let Change::Block { stream: Scope::Foreground, patch } = ch else { return None };
        let (block, ms) = match patch {
            Patch::FinishReply { block, duration, .. } => (*block, *duration),
            Patch::Put { block, .. } => match block.body {
                Body::Assistant { duration_ms: Some(ms), .. } => (block.id, ms),
                _ => return None,
            },
            _ => return None,
        };
        (turn.first..turn.end).contains(&block.0).then_some((block, ms))
    })
}

fn label(name: &str, id: u64) -> Option<String> {
    use unicode_segmentation::UnicodeSegmentation;
    let name = name.trim();
    if name.is_empty() || name.parse::<u64>() == Ok(id) || titles::private(name) {
        return None;
    }
    let mut parts = name.graphemes(true);
    let mut result: String = parts.by_ref().take(80).collect();
    if parts.next().is_some() {
        result.push('…');
    }
    Some(result)
}

impl Kind {
    fn text(&self, ru: bool, preview: bool) -> String {
        let say = |en, ru_text| if ru { ru_text } else { en };
        let (heading, detail) = match self {
            Kind::Limit(text) => return text.clone(),
            Kind::Reply(_) => (say("Work completed", "Работа завершена"), ""),
            Kind::Question => (say("Answer required", "Требуется ответ"), say("The agent is waiting for your answer.", "Агент ожидает вашего ответа.")),
            Kind::Permission => (say("Permission required", "Требуется разрешение"), say("An operation needs approval.", "Агент запрашивает разрешение на операцию.")),
            Kind::Failure => (say("Work stopped", "Работа остановлена"), say("Open the conversation for error details.", "Подробности ошибки доступны в чате.")),
            Kind::Quota => return syntra_core::phrase::pick(FailureKind::Quota.label(), ru).into_owned(),
            Kind::Lost => (say("Work stopped", "Работа остановлена"), say("The provider connection was lost.", "Потеряно соединение с провайдером.")),
            Kind::Task => (say("Background task completed", "Фоновая задача завершена"), say("Results are available in the conversation.", "Результаты доступны в чате.")),
            Kind::Agent => (say("Subagents finished", "Подагенты завершили работу"), say("Results are available in the conversation.", "Результаты доступны в чате.")),
        };
        if !preview {
            return heading.into();
        }
        if let Kind::Reply(ms) = self {
            return format!("{heading} · {}", crate::duration::elapsed(*ms, ru));
        }
        format!("{heading}\n{detail}")
    }
}

const HELD_LIMIT: usize = 16;

#[derive(Default)]
pub(super) struct Inbox {
    access: Access,
    deferred: Option<Destination>,
    held: VecDeque<Destination>,
    pending: VecDeque<Request>,
    seen: VecDeque<(SessionId, Key)>,
}

impl Inbox {
    pub(super) fn can_deliver(&self, respect_quiet: bool) -> bool {
        matches!(self.access, Access::Available | Access::Unknown) || self.access == Access::Quiet && !respect_quiet
    }

    pub(super) fn push(&mut self, r: Request) {
        if self.pending.len() >= 64 {
            self.pending.pop_front();
        }
        self.pending.push_back(r);
    }
}

impl App {
    pub fn next_notification(&mut self) -> Option<Request> {
        self.desktop.pending.pop_front()
    }

    pub fn notification_access(&mut self, state: Access) {
        if self.desktop.access != state {
            self.desktop.access = state;
            if self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) {
                self.refresh_choices();
            }
        }
    }

    pub fn activate_notification(&mut self, dest: Destination, cx: &mut dyn WindowCx) {
        if self.closing || self.desktop.held.len() >= HELD_LIMIT {
            return;
        }
        if cx.mark_held_input() {
            self.desktop.held.push_back(dest);
        } else {
            self.follow_notification(dest, cx);
        }
    }

    pub(super) fn follow_held_notification(&mut self, cx: &mut dyn WindowCx) {
        if let Some(dest) = self.desktop.held.pop_front().filter(|_| !self.closing) {
            self.follow_notification(dest, cx);
            cx.request_frame();
        }
    }

    fn follow_notification(&mut self, dest: Destination, cx: &mut dyn WindowCx) {
        if self.gallery.visible() {
            self.close_gallery(cx);
        }
        if self.popup.as_ref().is_some_and(|p| p.confirmation() || matches!(p.kind, Panel::Confirm(..)) || p.editable() && !p.editor.draft.text.is_empty()) {
            self.desktop.deferred = Some(dest);
            self.inform(if self.lang().0 { "Переход к чату после закрытия диалога." } else { "The chat will open when this dialog closes." });
            return;
        }
        self.open_notification(dest);
    }

    pub(super) fn resume_notification(&mut self) {
        if self.popup.is_none() && !self.gallery.visible() && !self.closing {
            if let Some(dest) = self.desktop.deferred.take() {
                self.open_notification(dest);
            }
        }
    }

    fn open_notification(&mut self, dest: Destination) {
        self.desktop.deferred = None;
        if !self.chats.contains_key(&dest.session) {
            self.error(if self.lang().0 { "Чат удалён или больше недоступен." } else { "The conversation was deleted or is no longer available." });
            return;
        }
        let old = self.active();
        self.popup = None;
        self.close_stats();
        self.reveal_attention(dest.session, dest.block);
        self.changed_layout(old);
        self.refresh_docs = true;
    }

    pub(super) fn notification_status_item(&self) -> Item {
        let ru = self.lang().0;
        let say = |en, ru_text| if ru { ru_text } else { en };
        let hint = match self.desktop.access {
            Access::Available => say("The notification service is available", "Служба уведомлений доступна"),
            Access::Unavailable => say("Service unavailable. Check your desktop settings.", "Служба недоступна. Проверьте настройки системы."),
            Access::Denied => say("Enable notifications for Syntra in system settings", "Разрешите уведомления Syntra в настройках ОС"),
            Access::Quiet => say("The system currently requests silence", "Сейчас действует тихий режим системы"),
            Access::Unknown => say("Check notification permissions in system settings", "Проверьте разрешения в настройках системы"),
        };
        Item::new(say("System settings", "Настройки системы"), Action::Setting(Setting::NotifySettings)).value(self.lang().t(L::Open)).help(hint)
    }

    pub(super) fn test_notification(&mut self) {
        let prefs = self.settings.notifications;
        let mut card = notification::Card::message(notification::Source::Syntra, notification::Level::Info, "Syntra".into(), Instant::now());
        card.body = Some(if self.lang().0 { "Тестовое уведомление" } else { "Test notification" }.into());
        self.desktop.push(card.desktop(None, prefs.sounds, prefs.quiet));
    }

    pub(super) fn muted(&self, id: ScopeId, now: i64) -> bool {
        let until = match id {
            ScopeId::Chat(id) => self.settings.muted_chats.get(&id),
            ScopeId::Project(id) => self.settings.muted_projects.get(&id),
        };
        until.is_some_and(|end| *end > now)
    }

    pub(super) fn mute(&mut self, id: ScopeId, period: Period) {
        let now = now_ms();
        let end = period.deadline(now, self.zone.offset(now));
        let v = &mut self.settings;
        match id {
            ScopeId::Project(id) => {
                v.muted_projects.insert(id, end);
            }
            ScopeId::Chat(id) => {
                v.muted_chats.insert(id, end);
            }
        }
        v.muted_chats.retain(|id, t| *t > now && self.chats.contains_key(id));
        v.muted_projects.retain(|id, t| *t > now && self.projects.iter().any(|project| project.id == *id));
        self.sidebar_dirty = true;
        self.save_settings();
    }

    pub(super) fn mute_item(&self, id: ScopeId) -> Item {
        let ru = self.lang().0;
        let state = match (self.muted(id, now_ms()), ru) {
            (true, true) => "Отключены",
            (true, false) => "Muted",
            _ => "›",
        };
        Item::new(if ru { "Уведомления" } else { "Notifications" }, Action::Open(Panel::Mute(id))).value(state)
    }

    pub(super) fn mute_entries(&self, id: ScopeId) -> Vec<Item> {
        let row = |en, ru, period| Item::new(if self.lang().0 { ru } else { en }, Action::Mute(id, period));
        let mut rows = vec![
            row("Mute for 1 hour", "Отключить на 1 час", Period::Hour),
            row("Mute for 8 hours", "Отключить на 8 часов", Period::Eight),
            row("Mute until tomorrow", "Отключить до завтра", Period::Tomorrow),
            row("Mute indefinitely", "Отключить бессрочно", Period::Always),
        ];
        if self.muted(id, now_ms()) {
            rows.insert(0, row("Unmute", "Включить уведомления", Period::Off));
        }
        rows
    }

    pub(super) fn limit_alert(&mut self, w: &Interruption) {
        let prefs = self.settings.notifications;
        if !(if w.phase == LimitPhase::Running { prefs.replies } else { prefs.errors }) {
            return;
        }
        let l = self.lang();
        let text = match w.phase {
            LimitPhase::Running => if l.0 { "Работа возобновлена" } else { "Work resumed" }.into(),
            LimitPhase::Review => if l.0 { "Работа приостановлена · Проверьте чат" } else { "Work paused · Review required" }.into(),
            phase if phase.scheduled() && w.limit.resets_at_ms.is_none() => if l.0 { "Лимит исчерпан · Ждём подтверждения доступности" } else { "Limit reached · Waiting for confirmed availability" }.into(),
            phase if phase.scheduled() => format!("{} · {}", l.t(L::UsageStopped), self.reset_time(w, now_ms())),
            LimitPhase::Question => if l.0 { "Лимит исчерпан · Выберите, продолжать ли работу" } else { "Limit reached · Choose whether to continue" }.into(),
            _ => if l.0 { "Лимит исчерпан · Работа приостановлена" } else { "Limit reached · Work paused" }.into(),
        };
        self.announce_event(w.session, None, Key::Limit(w.generation.clone(), w.phase), Kind::Limit(text));
    }

    fn announce_event(&mut self, session: SessionId, block: Option<BlockId>, key: Key, kind: Kind) {
        let Some(c) = self.chats.get(&session) else { return };
        let entry = (session, key);
        if self.desktop.seen.contains(&entry) {
            return;
        }
        if self.desktop.seen.len() >= 512 {
            self.desktop.seen.pop_front();
        }
        self.desktop.seen.push_back(entry);
        let prefs = self.settings.notifications;
        let project = c.meta.project;
        let now = now_ms();
        if self.closing || !prefs.desktop || self.muted(ScopeId::Project(project), now) || self.muted(ScopeId::Chat(session), now) {
            return;
        }
        if !self.attention.background() {
            let visible = self.visible_session_ids().any(|id| id == session);
            if prefs.background_only || (!visible && !prefs.other_chats) {
                return;
            }
            if visible && !self.stats.open && c.scope == Scope::Foreground && self.popup.is_none() && !self.gallery.visible() && c.current().is_some_and(|s| !s.loading && (s.view.following() || block.is_some_and(|b| s.visible.contains(&b.0)))) {
                return;
            }
        }
        let l = self.lang();
        let hidden = if l.0 { "Чат" } else { "Chat" };
        let title = if prefs.show_titles() { label(&c.title(l), session.0).unwrap_or_else(|| hidden.into()) } else { hidden.into() };
        let mut body = kind.text(l.0, prefs.previews);
        if matches!(kind, Kind::Quota) {
            body = format!("{} · {body}", c.meta.provider.label());
            let scope = QuotaScope { provider: c.meta.provider, target: c.meta.root.target.clone(), login: c.meta.history.login };
            if let Some(q) = self.quota.entry(&scope).filter(|q| q.availability == QuotaAvailability::Reported && q.blocked == Some(true)) {
                let mut resets = q.buckets.iter().filter(|m| matches!(m.bucket.status, BucketStatus::Exhausted | BucketStatus::Remaining(0)) && now.saturating_sub(m.at_ms) < STALE_AFTER_MS);
                if let Some(reset) = resets.next().and_then(|m| m.bucket.resets_at_ms).filter(|&t| t > now && resets.next().is_none()) {
                    let at = l.clock(self.zone.local(reset), self.zone.local(now));
                    body.push_str(&format!(" · {} {at}", l.t(L::Resets)));
                }
            }
        }
        if project.0 != 0 && !c.meta.projectless() {
            if let Some(name) = self.projects.iter().find(|p| p.id == project).and_then(|p| label(&p.name, project.0)) {
                body = format!("{name} · {body}");
            }
        }
        let level = match kind {
            Kind::Failure | Kind::Lost => notification::Level::Error,
            Kind::Question | Kind::Permission | Kind::Quota | Kind::Limit(_) => notification::Level::Warning,
            Kind::Reply(_) | Kind::Task | Kind::Agent => notification::Level::Success,
        };
        let mut card = notification::Card::message(notification::Source::Chat(session), level, title, Instant::now());
        card.body = Some(body);
        self.desktop.push(card.desktop(Some(Destination { session, project, block }), prefs.sounds, prefs.quiet));
    }

    pub(super) fn delivery_failure(&mut self, id: SessionId, message: NativeId) {
        if self.settings.notifications.errors {
            self.announce_event(id, None, Key::Delivery(message), Kind::Failure);
        }
    }

    pub(super) fn desktop_events(&mut self, b: &Batch) {
        let Some(c) = self.chats.get_mut(&b.session) else { return };
        if b.through <= c.alerts.through.max(c.revision) {
            return;
        }
        c.alerts.through = b.through;
        let prefs = self.settings.notifications;
        let queued = || c.waiting.iter().rev().flat_map(|batch| batch.changes.iter().rev());
        let workers_before = || queued().find_map(|ch| if let Change::Workers(w) = ch { Some(w) } else { None }).unwrap_or(&c.workers);
        let mut status = None;
        let mut changed_workers = None;
        let mut failure = None;
        let mut events = Vec::new();
        for change in b.changes.iter() {
            match change {
                Change::Status(s) => status = Some(s.as_ref()),
                Change::Block { stream: Scope::Foreground, patch: Patch::Put { block, .. } } => {
                    if let Body::User { key, delivery: Delivery::Rejected | Delivery::Unconfirmed, .. } = &block.body {
                        failure = Some((Some(block.id), Key::Delivery(key.clone()), Kind::Failure));
                    }
                }
                Change::Workers(workers) => {
                    changed_workers = Some(workers);
                    if !prefs.tasks && !prefs.agents {
                        continue;
                    }
                    let agents_done = prefs.agents && !workers.has_running_agents();
                    let mut group = None;
                    for old in workers_before().all().iter().filter(|w| w.status == WorkerStatus::Running) {
                        let eligible = match old.kind {
                            WorkerKind::Agent => agents_done && group.is_none(),
                            WorkerKind::Task => prefs.tasks && old.parent.is_none(),
                        };
                        if !eligible || !workers.get(&old.id).is_some_and(|new| new.kind == old.kind && new.run == old.run && new.status == WorkerStatus::Completed) {
                            continue;
                        }
                        let key = Key::Worker(old.id.clone(), old.run);
                        match old.kind {
                            WorkerKind::Agent => group = Some((None, key, Kind::Agent)),
                            WorkerKind::Task => events.push((None, key, Kind::Task)),
                        }
                    }
                    events.extend(group);
                }
                _ => {}
            }
        }
        if status.is_none() && failure.is_none() && events.is_empty() && (changed_workers.is_none() || c.alerts.deferred.is_none()) {
            return;
        }
        let before = queued().find_map(|ch| if let Change::Status(s) = ch { Some(s.as_ref()) } else { None }).unwrap_or(&c.status);
        if let Some(s) = status {
            for a in s.approvals.iter().filter(|a| !a.answered && !before.approvals.iter().any(|old| old.request.id == a.request.id)) {
                let question = matches!(a.request.subject, ApprovalSubject::Questions(_));
                if if question { prefs.questions } else { prefs.approvals } {
                    events.push((Some(a.block), Key::Request(a.request.id), if question { Kind::Question } else { Kind::Permission }));
                }
            }
            if let Some(block) = s.question_block().filter(|block| prefs.questions && before.question_block() != Some(*block)) {
                events.push((Some(block), Key::Question(s.connection, block), Kind::Question));
            }
            let interrupted = before.turn.as_ref().is_some_and(|t| t.interrupting);
            if !interrupted && s.finished_turns > before.finished_turns && matches!(s.last_outcome, Some(TurnOutcome::Failed { .. } | TurnOutcome::Unknown)) {
                if let Some(id) = &s.last_finished_turn {
                    let key = Key::Turn(s.connection, id.clone());
                    let turn = b.changes.iter().find_map(|ch| match ch {
                        Change::Turn(t) if &t.turn == id => Some(t),
                        _ => None,
                    });
                    let kind = if s.failure == Some(FailureKind::Quota) { Kind::Quota } else { Kind::Failure };
                    failure = Some((turn.and_then(|t| t.end.checked_sub(1)).map(BlockId), key, kind));
                }
            }
            if interrupted || (s.finished_turns > before.finished_turns && s.last_outcome == Some(TurnOutcome::Interrupted)) {
                failure = None;
            } else if let Link::Lost { reason, .. } = &s.link {
                if *reason != DisconnectReason::Requested && !matches!(before.link, Link::Lost { .. }) && failure.is_none() && (before.turn.is_some() || workers_before().has_running_agents()) && before.failure.is_none() {
                    failure = Some((None, Key::Lost(before.connection), Kind::Lost));
                }
            }
        }
        let current = status.unwrap_or(before);
        if c.meta.provider == ProviderKind::Claude && (current.turn.is_some() || current.finished_turns > before.finished_turns) {
            events.retain(|(_, _, kind)| !matches!(kind, Kind::Agent));
        }
        if failure.is_some() || current.failure.is_some() {
            c.alerts.deferred = None;
            events.retain(|(_, _, kind)| !matches!(kind, Kind::Agent | Kind::Task));
        } else if !prefs.replies || (prefs.questions && current.question_block().is_some()) || current.turn.is_some() || current.last_finished_turn.is_none() {
            c.alerts.deferred = None;
        } else if current.finished_turns > before.finished_turns {
            c.alerts.deferred = final_reply(before, current, b);
        }
        if let (Some((block, ms)), Some(id)) = (c.alerts.deferred, &current.last_finished_turn) {
            let workers = changed_workers.unwrap_or_else(workers_before);
            if !workers.has_running_agents() {
                c.alerts.deferred = None;
                events.push((Some(block), Key::Turn(current.connection, id.clone()), Kind::Reply(ms)));
            }
        }
        if prefs.errors && c.limit_phase.is_none() {
            events.extend(failure);
        }
        for (block, key, kind) in events {
            self.announce_event(b.session, block, key, kind);
        }
    }
}

#[cfg(test)]
mod tests;
