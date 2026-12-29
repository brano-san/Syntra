use super::*;

impl App {
    pub(super) fn begin_clear(&mut self, session: SessionId, revision: u64, connection: Option<ConnectionId>, turn: Option<NativeId>) {
        if !self.can_clear(session) || self.chats.get(&session).is_none_or(|c| c.status.connection != connection || c.status.turn.as_ref().map(|t| &t.id) != turn.as_ref() || (turn.is_none() && c.revision != revision)) {
            self.error(self.lang().t(L::ClearBusy));
            return;
        }
        let Some(c) = self.chats.get_mut(&session) else { return };
        if let Some((request, _)) = c.title_request.take() {
            self.effects.push(Effect::SideCancel { session, request });
        }
        c.editor.draft.requires_fresh_context = true;
        c.editor.changed();
        c.editor.due = None;
        self.effects.push(c.save_draft());
        let revision = c.revision;
        let mut meta = c.meta.clone();
        meta.clear_context();
        let mut reset = Chat::stored(StoredSession { meta, revision, blocks: 0, workers: Default::default(), draft: Default::default(), view: Default::default() });
        std::mem::swap(&mut reset.editor, &mut c.editor);
        reset.show(&mut self.effects);
        let mut previous = Box::new(std::mem::replace(c, reset));
        for stream in previous.streams.values_mut() {
            stream.visible = 0..0;
        }
        c.clearing = Some(previous);
        self.sidebar_dirty = true;
        self.refresh_docs = true;
        self.focus_field(Field::Composer(session));
        self.effects.push(Effect::ClearSession { session, connection, turn, revision });
    }

    pub(super) fn finish_clear(&mut self, session: SessionId, revision: Option<u64>, released: bool) {
        let Some(c) = self.chats.get_mut(&session) else { return };
        let Some(mut previous) = c.clearing.take() else { return };
        self.sidebar_dirty = true;
        self.refresh_docs = true;
        let Some(revision) = revision else {
            if released {
                previous.opened = false
            }
            previous.clear_failed = true;
            previous.meta.project = c.meta.project;
            std::mem::swap(&mut previous.editor, &mut c.editor);
            previous.attaching = c.attaching;
            if c.streams.is_empty() {
                previous.hide(&mut self.effects);
            }
            *c = *previous;
            return;
        };
        c.revision = revision;
        c.editor.draft.requires_fresh_context = false;
        if c.pending.is_none() {
            c.editor.changed();
        }
        self.sides.remove(&session);
        if self.closing {
            c.pending = None;
        }
        let mut title = None;
        if let Some(p) = &c.pending {
            if self.settings.enabled(c.meta.provider) && !c.meta.archived {
                c.provisional = !c.meta.titled_by_user;
                if c.provisional {
                    title = titles::local(&p.text);
                    if c.meta.provider == ProviderKind::Claude && self.settings.claude_model_titles {
                        c.title_excerpt = titles::claude_excerpt(&p.text);
                    }
                }
                c.started = true;
                c.opened = true;
                self.effects.push(Effect::OpenSession { meta: c.meta.clone(), open: Open::New { wanted: native() } });
                self.effects.push(Effect::Submit(p.clone()));
            } else {
                c.pending = None;
                self.error(self.lang().t(L::EnableProvider));
            }
        }
        for stream in previous.streams.into_values() {
            if !stream.document.is_empty() {
                self.effects.push(Effect::ReleaseHistory(DetachedHistory(Arc::new(stream.document))));
            }
        }
        if let Some(title) = title {
            self.edit_meta(session, SessionEdit::SuggestedTitle(title));
        }
        if self.stats.open {
            self.stats_request(syntra_core::statistics::Task::Load);
        }
    }
}
