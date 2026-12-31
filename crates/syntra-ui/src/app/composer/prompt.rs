use super::*;

pub(in crate::app) struct PromptSuggestion {
    revision: u64,
    pub(super) too_narrow: bool,
    pub(super) text: Option<String>,
}

impl Chat {
    pub(in crate::app) fn invalidate_pending_suggestion(&mut self) {
        self.prompt_suggestion = self.prompt_suggestion.take().filter(|s| s.text.is_some());
    }
}

impl App {
    fn can_suggest_prompt(&self, id: SessionId) -> bool {
        let Some(c) = self.chats.get(&id) else { return false };
        self.settings.prompt_suggestions
            && self.settings.enabled(c.meta.provider)
            && !self.closing
            && !c.meta.archived
            && c.scope == Scope::Foreground
            && c.status.link == Link::Ready
            && c.status.activity() == Activity::Quiet
            && c.status.failure.is_none()
            && c.status.async_questions.is_none()
            && c.status.last_outcome == Some(TurnOutcome::Completed)
            && c.pending.is_none()
            && c.queued.is_none()
            && c.outbox.adding.is_none()
            && c.outbox.taking.is_none()
            && !c.outbox.state.busy
            && c.outbox.state.items.is_empty()
            && c.attaching == 0
            && c.editor.draft.attachments.is_empty()
            && c.editor.draft.text.is_empty()
            && c.editor.preedit.text.is_empty()
            && !self.dictation.is_some_and(|(_, session, _)| session == id)
            && self.folder_status(id).is_none()
            && !self.requests.values().any(|r| matches!(r, Request::Clipboard(Recipient::Composer(s)) | Request::Files(s) if *s == id))
    }

    pub(in crate::app) fn prepare_prompt_suggestion(&mut self, id: SessionId) {
        if !self.can_suggest_prompt(id) || self.layout.session_tab(id).is_none() {
            return;
        }
        let Some(c) = self.chats.get_mut(&id) else { return };
        let (Some(connection), Some(turn)) = (c.status.connection, &c.status.last_finished_turn) else { return };
        c.prompt_suggestion = Some(PromptSuggestion { revision: c.editor.draft.revision, text: None, too_narrow: false });
        if c.meta.provider == ProviderKind::Codex {
            self.effects.push(Effect::SuggestPrompt { session: id, connection, turn: turn.clone() });
        }
    }

    pub(in crate::app) fn receive_prompt_suggestion(&mut self, id: SessionId, connection: ConnectionId, turn: NativeId, text: String) {
        if !self.settings.prompt_suggestions || text.trim().is_empty() || text.contains(char::is_control) {
            return;
        }
        if let Some(c) = self.chats.get_mut(&id).filter(|c| !c.waiting.is_empty()) {
            let latest = c.waiting.iter().rev().flat_map(|b| b.changes.iter().rev()).find_map(|change| if let Change::Status(s) = change { Some(s) } else { None });
            if latest.is_some_and(|s| s.connection == Some(connection) && s.last_finished_turn.as_ref() == Some(&turn)) && c.editor.draft.text.is_empty() && c.editor.preedit.text.is_empty() && c.editor.draft.attachments.is_empty() {
                c.held_prompt = Some((c.editor.draft.revision, connection, turn, text));
            }
            return;
        }
        if !self.can_suggest_prompt(id) {
            return;
        }
        let Some(c) = self.chats.get_mut(&id) else { return };
        if c.status.connection != Some(connection) || c.status.last_finished_turn.as_ref() != Some(&turn) {
            return;
        }
        if let Some(s) = c.prompt_suggestion.as_mut().filter(|s| s.revision == c.editor.draft.revision && s.text.is_none()) {
            s.text = Some(text);
        }
    }

    pub(super) fn prompt_suggestion_visible(&self, id: SessionId) -> bool {
        self.can_suggest_prompt(id) && self.chats.get(&id).is_some_and(|c| c.prompt_suggestion.as_ref().is_some_and(|s| s.text.is_some()))
    }

    pub(in crate::app) fn prompt_suggestion_key(&mut self, key: Key, repeat: bool) -> bool {
        let Some(Field::Composer(id)) = self.field() else { return false };
        if self.suggestions.is_some() || self.capture.is_some() || !self.prompt_suggestion_visible(id) || self.chats[&id].prompt_suggestion.as_ref().is_some_and(|s| s.too_narrow) {
            return false;
        }
        if !repeat {
            if let Some(c) = self.chats.get_mut(&id) {
                if let Some(text) = c.prompt_suggestion.take().and_then(|s| s.text).filter(|_| key == Key::Tab) {
                    c.vim_normal = false;
                    c.editor.insert(&text, false);
                }
            }
        }
        true
    }
}

pub(super) fn badge_width<B: TextBackend>(ui: &mut Ui<'_, B>) -> f32 {
    ui.measure("Tab", Style::Caption) + 12. * ui.scale
}

pub(super) fn draw<B: TextBackend>(ui: &mut Ui<'_, B>, area: Rect, text: &str, width: f32) {
    let (p, k) = (ui.palette, ui.scale);
    let height = ui.line_height(Style::Caption).min(area.h);
    let room = (area.w - width - 10. * k).max(0.);
    let hint = Rect::new(area.x + 2. * k, area.y, room, area.h);
    let used = ui.label(hint, text, Style::Prose, p.secondary);
    let badge = Rect::new((hint.x + used + 8. * k).min(area.right() - width), area.y + (area.h - height) * 0.5, width, height);
    ui.gfx.dl.round_rect(badge, p.track, 4. * k);
    ui.gfx.dl.outline(badge, p.outline, 4. * k, k);
    center(ui, badge, "Tab", Style::Caption, p.secondary);
}
