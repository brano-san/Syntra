use super::*;

impl Engine {
    pub(super) fn abort_resume(&mut self, id: SessionId) {
        if let Some(sub) = self.sessions.get_mut(&id).and_then(|s| s.resuming.take()) {
            self.submit_result(id, sub.message, false);
        }
    }

    pub(super) fn recover(&mut self, id: SessionId, restart: bool) {
        let Some(s) = self.sessions.get_mut(&id) else { return };
        if !self.settings.enabled(s.meta.provider) || s.meta.settings.awaiting_catalog || s.meta.archived || s.failed || s.binding.is_some() || s.connection().is_some() || s.replacing || s.meta.history.issue.is_none() {
            return;
        }
        let Some(key) = s.meta.external_id.clone() else { return };
        if !restart && s.meta.history.issue == Some(DisconnectReason::StopUnconfirmed) {
            return;
        }
        if restart {
            if s.meta.history.issue == Some(DisconnectReason::AccountMismatch) {
                return;
            }
            s.replacing = true;
            s.open = Open::New { wanted: NativeId::unique() };
        } else {
            s.open = Open::Resume(key);
        }
        let scope = s.scope();
        self.replace_wait(id);
        self.start(scope, Some(id));
    }

    fn account_tag(&self, conn: ConnectionId) -> Option<u64> {
        self.processes.get(&conn)?.account_tag()
    }

    pub(super) fn history_lost(&mut self, id: SessionId, conn: ConnectionId, mut reason: DisconnectReason) -> DisconnectReason {
        let current = self.account_tag(conn);
        let Some(s) = self.sessions.get_mut(&id).filter(|s| s.connection() == Some(conn)) else { return reason };
        if reason == DisconnectReason::MissingHistory {
            let facts = self.facts.get(&s.meta.root.target);
            reason = match (s.meta.history.account, current) {
                _ if self.processes.get(&conn).is_some_and(|p| p.signed_out) => DisconnectReason::SignedOut,
                _ if facts.is_some_and(|f| s.meta.root.target.accepts(s.meta.facts.as_deref(), f).is_err()) => DisconnectReason::TargetMismatch,
                (Some(a), Some(b)) if a != b => DisconnectReason::AccountMismatch,
                (Some(_), Some(_)) if facts.is_some() && s.meta.facts.is_some() => DisconnectReason::MissingHistory,
                _ => DisconnectReason::HistoryUnverified,
            };
        }
        if matches!(reason, DisconnectReason::StopUnconfirmed | DisconnectReason::HistoryUnverified | DisconnectReason::MissingHistory | DisconnectReason::AccountMismatch) && s.meta.external_id.is_some() && !s.replacing {
            Arc::make_mut(&mut s.meta.history).issue = Some(reason);
            self.save_history(id);
        }
        reason
    }

    pub(super) fn history_ready(&mut self, conn: ConnectionId, id: SessionId) {
        let current = self.account_tag(conn);
        let legacy = self.processes.get(&conn).and_then(|p| p.adapter.legacy_account_tag());
        let Some(s) = self.sessions.get_mut(&id) else { return };
        let history = Arc::make_mut(&mut s.meta.history);
        let migrate = current.is_some() && current != history.account && (history.account.is_none() || history.account == legacy);
        let cleared_turn = s.meta.provider == ProviderKind::ZCode && history.zcode_turn.take().is_some();
        let verified_qwen = s.meta.provider == ProviderKind::Qwen && matches!(s.open, Open::Resume(_)) && !history.qwen_native && history.qwen_legacy.take().is_some();
        history.qwen_native |= verified_qwen;
        let changed = history.issue.take().is_some() || migrate || cleared_turn || verified_qwen;
        if migrate {
            history.account = current;
        }
        if changed && s.bound {
            self.save_history(id);
        }
    }

    pub(super) fn save_history(&mut self, id: SessionId) {
        let Some(s) = self.sessions.get(&id) else { return };
        let meta = s.meta.clone();
        self.emit(Update::SessionMeta(meta.clone()));
        self.write(Write::History { expected: meta.external_id.clone(), meta: Box::new(meta), boundary: None });
    }

    pub(super) fn replace_history(&mut self, conn: ConnectionId, id: SessionId, ready: SessionReady) {
        let current = self.account_tag(conn);
        let Some(slot) = self.sessions.get_mut(&id) else { return };
        let Some(expected) = slot.meta.external_id.clone() else { return };
        let mut meta = Box::new(slot.meta.clone());
        let history = Arc::make_mut(&mut meta.history);
        history.deferred_creation = matches!(meta.provider, ProviderKind::Claude | ProviderKind::ZCode);
        history.zcode_turn = None;
        history.qwen_native = meta.provider == ProviderKind::Qwen;
        history.qwen_legacy = None;
        history.qwen_cursor = None;
        history.previous.push((expected.clone(), history.account));
        history.account = current;
        history.issue = None;
        history.context = None;
        meta.facts = self.facts.get(&meta.root.target).cloned().map(Arc::new);
        meta.external_id = Some(ready.external_id.clone());
        slot.binding = meta.external_id.clone();
        slot.bound = false;
        slot.state.apply(SessionEvent { connection: conn, session: id, scope: Scope::Foreground, at_ms: self.ms, event: AgentEvent::Ready(ready) });
        slot.state.note(self.ms, syntra_core::phrase!("New thread · Earlier messages are local only", "Новая ветка · Предыдущие сообщения сохранены только локально"));
        let boundary = slot.state.take_batch();
        self.commit();
        self.write(Write::History { meta, expected: Some(expected), boundary });
    }

    pub(super) fn history_bound(&mut self, meta: SessionMeta, boundary: Batch) {
        let id = meta.id;
        let saved = if let Some(slot) = self.sessions.get_mut(&id) {
            slot.replacing = false;
            slot.bound = true;
            slot.binding = None;
            if let Some(external) = &meta.external_id {
                slot.open = super::connections::reopen(&meta, external);
            }
            slot.published = slot.published.max(boundary.through);
            &mut slot.meta
        } else if let Some((saved, resume)) = self.saved.get_mut(&id) {
            resume.through = resume.through.max(boundary.through);
            saved
        } else {
            return;
        };
        saved.history = meta.history;
        saved.external_id = meta.external_id;
        saved.facts = meta.facts;
        let updated = saved.clone();
        self.emit(Update::SessionMeta(updated));
        self.emit(Update::Session(boundary));
    }
}
