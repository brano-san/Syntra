use super::*;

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
}

impl Notice {
    pub(super) fn mark(self) -> Option<Mark> {
        self.answer.map(|_| Mark::Answer).or(self.result)
    }

    pub(super) fn status(&mut self, before: &SessionStatus, after: &SessionStatus) -> bool {
        let mut new = false;
        let mut answer = None;
        for a in after.approvals.iter().filter(|a| !a.answered) {
            let added = !before.approvals.iter().any(|b| !b.answered && b.request.id == a.request.id);
            new |= added;
            if answer.is_none() && (added || self.answer.is_some_and(|first| a.block >= first)) {
                answer = Some(a.block);
            }
        }
        self.answer = answer;
        if after.finished_turns > before.finished_turns {
            match after.last_outcome {
                Some(TurnOutcome::Completed) => {
                    self.result = Some(Mark::Finished);
                    new = true;
                }
                Some(TurnOutcome::Failed { .. } | TurnOutcome::Unknown) => {
                    self.fail();
                    new = true;
                }
                _ => {}
            }
        }
        if matches!(after.link, Link::Lost { .. }) && before.link != after.link {
            self.fail();
            new = true;
        }
        new
    }

    pub(super) fn fail(&mut self) {
        self.result = Some(Mark::Failed);
    }
}

#[derive(Default)]
pub(super) struct Window {
    pub(super) projects: HashMap<ProjectId, Mark>,
    pub(super) muted: bool,
    lost_focus: bool,
    frame_unfocused: bool,
    hidden: bool,
    pending: bool,
    requested: bool,
}

impl Window {
    pub(super) fn event(&mut self, event: &Event) {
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

    fn background(&self) -> bool {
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
        self.pending |= self.background() && !self.muted && !self.requested;
    }

    pub(super) fn flush(&mut self, cx: &mut dyn WindowCx) {
        if std::mem::take(&mut self.pending) && self.background() && !self.muted && !self.requested {
            self.requested = true;
            cx.attention();
        }
    }
}

impl App {
    pub fn window_attention(&self) -> bool {
        !self.attention.muted
    }

    pub fn set_window_attention(&mut self, enabled: bool) {
        self.attention.muted = !enabled;
    }

    pub fn attention_setting_error(&mut self) {
        self.error(self.lang().t(L::AttentionSettingError))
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
        let (mark, id) = self.chats.values().filter_map(|c| Some((c.notice.mark()?, c.meta.id))).min()?;
        let c = self.chats.get(&id)?;
        let block = match mark {
            Mark::Answer => c.notice.answer,
            _ if c.scope != Scope::Foreground => c.blocks.checked_sub(1).map(BlockId),
            _ => None,
        };
        Some((id, block))
    }

    pub(super) fn acknowledge(&mut self, id: SessionId) {
        if self.attention.background() || self.popup.is_some() {
            return;
        }
        if let Some(c) = self.chats.get_mut(&id) {
            if c.scope == Scope::Foreground && c.notice.mark().is_some() && c.current().is_some_and(|s| !s.loading && (s.document.is_empty() || s.document.loaded_bytes() > 0)) {
                c.notice = Notice::default();
                self.sidebar_dirty = true;
            }
        }
    }
}

#[cfg(test)]
mod tests;
