use super::*;
use syntra_core::records::{UnreadResult, WorkResult};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum Mark {
    Answer,
    Failed,
    Finished,
}

impl Mark {
    pub(super) fn label(self) -> L {
        match self {
            Self::Answer => L::Attention,
            Self::Failed => L::ChatFailed,
            Self::Finished => L::ChatFinished,
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Notice {
    answer: Option<BlockId>,
    result: Option<Mark>,
    waiting_for_agents: bool,
}

impl Notice {
    pub(super) fn restore(result: Option<UnreadResult>) -> Self {
        Self {
            result: result.map(|r| match r {
                UnreadResult::Completed => Mark::Finished,
                UnreadResult::Failed => Mark::Failed,
            }),
            ..Self::default()
        }
    }

    pub(super) fn unread(self) -> Option<UnreadResult> {
        match self.result {
            Some(Mark::Failed) => Some(UnreadResult::Failed),
            Some(Mark::Finished) => Some(UnreadResult::Completed),
            _ => None,
        }
    }

    pub(super) fn dismiss_question(&mut self, block: BlockId) -> bool {
        if self.answer != Some(block) {
            return false;
        }
        self.answer = None;
        true
    }

    pub(super) fn mark(self) -> Option<Mark> {
        self.answer.map(|_| Mark::Answer).or(self.result)
    }

    pub(super) fn status(&mut self, before: &SessionStatus, after: &SessionStatus, prefs: Notifications) -> bool {
        self.session(before, after, &Workers::default(), prefs, false)
    }

    pub(super) fn session(&mut self, before: &SessionStatus, after: &SessionStatus, workers: &Workers, prefs: Notifications, replay: bool) -> bool {
        let mut new = false;
        let mut answer = None;
        for a in after.approvals.iter().filter(|a| !a.answered) {
            let added = !before.approvals.iter().any(|b| !b.answered && b.request.id == a.request.id);
            new |= added && if matches!(a.request.subject, ApprovalSubject::Questions(_)) { prefs.questions } else { prefs.approvals };
            if answer.is_none() && (added || self.answer.is_some_and(|first| a.block >= first)) {
                answer = Some(a.block);
            }
        }
        if let Some(block) = after.question_block() {
            let added = before.question_block() != Some(block);
            new |= added && prefs.questions;
            if added || self.answer == Some(block) {
                answer.get_or_insert(block);
            }
        }
        self.answer = answer;
        let lost = connection_lost(before, after);
        if replay {
            if lost {
                self.fail();
                new |= prefs.errors;
            }
            return new;
        }
        let finished = after.finished_turns > before.finished_turns;
        if after.turn.is_some() && after.turn_id() != before.turn_id() || finished {
            self.result = None;
            self.waiting_for_agents = false;
        }
        if after.turn.is_none() && finished {
            match after.last_outcome {
                Some(TurnOutcome::Completed) if workers.has_running_agents() => self.waiting_for_agents = true,
                Some(TurnOutcome::Completed) => {
                    self.result = Some(Mark::Finished);
                    new |= prefs.replies && (!prefs.questions || after.question_block().is_none());
                }
                Some(TurnOutcome::Failed { .. } | TurnOutcome::Unknown) => {
                    self.fail();
                    new |= prefs.errors;
                }
                _ => {}
            }
        }
        if lost {
            self.fail();
            new |= prefs.errors;
        }
        if after.failure.is_some() && before.failure.is_none() {
            self.fail();
            new |= prefs.errors;
        }
        new
    }

    pub(super) fn fail(&mut self) {
        self.waiting_for_agents = false;
        self.result = Some(Mark::Failed);
    }

    pub(super) fn agents_updated(&mut self, workers: &Workers, prefs: Notifications) -> bool {
        if !self.waiting_for_agents || workers.has_running_agents() {
            return false;
        }
        self.waiting_for_agents = false;
        self.result = Some(Mark::Finished);
        prefs.replies
    }
}

pub(super) fn connection_lost(before: &SessionStatus, after: &SessionStatus) -> bool {
    matches!(after.link, Link::Lost { .. }) && before.link != after.link && before.failure.is_none()
}

pub(super) fn worker_completed(before: &Workers, after: &Workers, prefs: Notifications) -> bool {
    if !prefs.agents && !prefs.tasks {
        return false;
    }
    before.all().iter().any(|old| {
        let enabled = match old.kind {
            WorkerKind::Agent => prefs.agents,
            WorkerKind::Task => prefs.tasks,
        };
        enabled && old.status == WorkerStatus::Running && after.get(&old.id).is_some_and(|new| new.kind == old.kind && new.run == old.run && new.status == WorkerStatus::Completed)
    })
}

#[derive(Default)]
pub(super) struct Window {
    pub(super) projects: HashMap<ProjectId, Mark>,
    pub(super) inherited: Option<(SessionId, u32)>,
    pub(super) pressed: Option<(f32, f32)>,
    lost_focus: bool,
    frame_unfocused: bool,
    hidden: bool,
    pending: bool,
    requested: bool,
}

impl Window {
    pub(super) fn event(&mut self, event: &Event) {
        if matches!(event, Event::Wheel { .. } | Event::Key { pressed: true, .. } | Event::Text(_) | Event::A11yInvoke(_)) {
            self.inherited = None;
        }
        match *event {
            Event::MouseDown { button: MouseButton::Left, x, y, .. } => self.pressed = Some((x, y)),
            Event::MouseUp { button: MouseButton::Left, .. } | Event::CaptureLost | Event::Focus(false) | Event::Visible(false) | Event::MouseLeave => self.pressed = None,
            _ => {}
        }
        match event {
            Event::Focus(focus) => {
                self.lost_focus = !focus;
                self.frame_unfocused = !focus;
                if *focus {
                    self.pending = false;
                    self.requested = false;
                }
            }
            Event::Visible(visible) => self.hidden = !visible,
            _ => {}
        }
    }

    pub(super) fn background(&self) -> bool {
        self.hidden || self.lost_focus || self.frame_unfocused
    }

    pub(super) fn frame_focus(&mut self, focused: bool) -> bool {
        if focused && self.frame_unfocused && !self.lost_focus {
            self.pending = false;
            self.requested = false;
        }
        self.frame_unfocused = !focused;
        !self.background()
    }

    pub(super) fn notify(&mut self) {
        self.pending |= self.background() && !self.requested;
    }

    pub(super) fn flush(&mut self, enabled: bool, cx: &mut dyn WindowCx) {
        if std::mem::take(&mut self.pending) && self.background() && enabled && !self.requested {
            self.requested = true;
            cx.attention();
        }
    }
}

impl Chat {
    pub(super) fn replays_completion(&self, status: &SessionStatus) -> bool {
        status.turn.is_none() && status.last_outcome.is_some() && self.work_result == Some(WorkResult::Dismissed) && self.completed_turn.as_ref().is_some_and(|(turn, blocks)| status.last_finished_turn.as_ref() == Some(turn) && self.blocks == *blocks)
    }

    pub(super) fn dismiss_work(&mut self, closing: bool) -> bool {
        if self.work_activity() != Activity::Quiet || self.limit_phase.is_some() {
            return false;
        }
        let unread = closing && self.notice.result.take().is_some();
        let stopped = self.work_result == Some(WorkResult::Stopped) && self.outbox.state.items.is_empty();
        let terminal = stopped || matches!(self.work_result, Some(WorkResult::Done | WorkResult::Failed)) || self.status.failure.is_some();
        if self.work_result == Some(WorkResult::Dismissed) || !terminal && !unread {
            return unread;
        }
        self.work_result = Some(WorkResult::Dismissed);
        true
    }

    fn result_seen(&self, loaded: bool, read: bool) -> bool {
        match self.work_result {
            _ if self.status.failure.is_some() => read,
            Some(WorkResult::Failed) => read,
            Some(WorkResult::Stopped) => loaded,
            _ => true,
        }
    }

    pub(super) fn pending_request(&self) -> Option<(L, BlockId)> {
        let mut permission = None;
        for item in self.status.approvals.iter().filter(|item| !item.answered) {
            if matches!(item.request.subject, ApprovalSubject::Questions(_)) {
                return Some((L::NeedsReply, item.block));
            }
            permission.get_or_insert((L::NeedsPermission, item.block));
        }
        permission
    }

    pub(super) fn pending_label(&self) -> Option<L> {
        self.pending_request().map(|(label, _)| label)
    }

    fn waits_for_answer(&self) -> bool {
        self.status.activity() == Activity::NeedsAnswer
    }

    pub(super) fn mark(&self) -> Option<Mark> {
        self.waits_for_answer().then_some(Mark::Answer).or(self.status.failure.map(|_| Mark::Failed)).or(self.notice.mark())
    }

    pub(super) fn failure_label(&self, lang: Lang) -> Option<String> {
        let failure = self.status.failure?;
        let mut label = syntra_core::phrase::pick(failure.label(), lang.0).into_owned();
        let active = self.workers.active();
        for (kind, count) in [(WorkerKind::Agent, active.agents), (WorkerKind::Task, active.tasks)] {
            if count > 0 {
                label.push_str(" · ");
                label.push_str(&lang.count(kind, count));
            }
        }
        Some(label)
    }
}

impl App {
    fn pending_status<'a>(&'a self, chat: &'a Chat) -> (u64, &'a SessionStatus) {
        let queued = self.queue.iter().filter_map(|update| match update {
            Update::Session(batch) if batch.session == chat.meta.id => Some(batch),
            _ => None,
        });
        let mut through = chat.revision;
        let mut status = &chat.status;
        for batch in chat.waiting.iter().chain(queued) {
            if batch.through > through {
                through = batch.through;
                if let Some(next) = batch.changes.iter().rev().find_map(|change| match change {
                    Change::Status(next) => Some(next.as_ref()),
                    _ => None,
                }) {
                    status = next;
                }
            }
        }
        (through, status)
    }

    pub(super) fn closing_completion(&self, t: TabId) -> Option<(SessionId, u64)> {
        let id = self.session(t)?;
        let chat = self.chats.get(&id)?;
        if chat.work_activity() == Activity::Quiet && (chat.work_result.is_some() || chat.notice.result.is_some() || chat.status.failure.is_some()) {
            return Some((id, chat.revision));
        }
        let (through, status) = self.pending_status(chat);
        let matches_turn = chat.status.turn.as_ref().is_none_or(|turn| status.last_finished_turn.as_ref() == Some(&turn.id));
        let terminal = status.failure.is_some() || status.last_outcome.is_some();
        (matches_turn && status.turn.is_none() && terminal).then_some((id, through))
    }

    pub(super) fn inherited_completion(&self) -> Option<(SessionId, u32)> {
        let id = self.current()?;
        let (_, status) = self.pending_status(self.chats.get(&id)?);
        status.turn.is_none().then_some((id, status.finished_turns))
    }

    pub(super) fn acknowledge_close(&mut self, id: SessionId, through: u64) {
        let Some(chat) = self.chats.get_mut(&id) else { return };
        if through > chat.revision {
            chat.close_through = Some(through);
        } else if through == chat.revision && chat.dismiss_work(true) {
            chat.save_view(&mut self.effects);
            self.sidebar_dirty = true;
        }
    }

    pub fn drain_background(&mut self) -> bool {
        if self.queue.is_empty() || !self.attention.background() {
            return false;
        }
        self.drain();
        !self.queue.is_empty()
    }

    pub fn attention_pending(&self) -> bool {
        self.attention.pending
    }

    pub(super) fn next_attention(&self) -> Option<(SessionId, Option<BlockId>)> {
        let unseen = self.chats.values().filter_map(|c| Some((c.notice.mark()?, c.meta.id))).min();
        let (mark, id) = unseen.or_else(|| {
            let current = self.current();
            let waiting = self.chats.values().filter(|c| c.waits_for_answer() && Some(c.meta.id) != current).map(|c| c.meta.id);
            waiting.min_by_key(|id| (Some(*id) < current, *id)).map(|id| (Mark::Answer, id))
        })?;
        let c = self.chats.get(&id)?;
        let block = match mark {
            Mark::Answer => c.notice.answer.or_else(|| c.status.approvals.iter().find(|a| !a.answered).map(|a| a.block)),
            _ => None,
        };
        Some((id, block))
    }

    pub(super) fn acknowledge(&mut self, id: SessionId) {
        if self.attention.background() || self.popup.is_some() || self.gallery.visible() || self.current() != Some(id) {
            return;
        }
        if let Some(c) = self.chats.get_mut(&id).filter(|c| c.scope == Scope::Foreground) {
            if self.attention.inherited == Some((id, c.status.finished_turns)) {
                return;
            }
            let loaded = c.current().is_some_and(|s| !s.loading);
            let read = c.current().is_some_and(|s| loaded && s.view.following() && (s.document.is_empty() || c.blocks.checked_sub(1).is_some_and(|i| s.document.block(BlockId(i)).is_some())));
            if let Some(s) = c.current().filter(|_| loaded && c.notice.mark().is_some()) {
                let before = c.notice;
                let mut next = before;
                if read {
                    next.result = None;
                }
                if next.answer.is_some_and(|id| s.visible.contains(&id.0) && s.document.block(id).is_some()) {
                    next.answer = None;
                }
                c.notice = next;
                self.sidebar_dirty |= before != next;
            }
            if c.result_seen(loaded, read) && c.dismiss_work(false) {
                c.save_view(&mut self.effects);
                self.sidebar_dirty = true;
            }
            if c.interrupted && c.current().is_some_and(|s| !s.loading && s.view.following()) {
                c.interrupted = false;
                c.save_view(&mut self.effects);
                self.sidebar_dirty = true;
            }
        }
    }
}

#[cfg(test)]
mod tests;
