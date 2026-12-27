use super::*;

#[derive(Default)]
pub(super) struct PanelState {
    pub awaiting_slash: bool,
    pub state: QueueView,
    pub adding: Option<Arc<QueueItem>>,
    pub taking: Option<(Arc<QueueItem>, u64)>,
    offset: usize,
    visible: usize,
    area: Rect,
}

impl PanelState {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.state.items.len() > self.visible && x >= self.area.x && y >= self.area.y && x < self.area.right() && y < self.area.bottom()
    }

    pub fn scroll(&mut self, down: bool) {
        self.offset = if down { (self.offset + 1).min(self.state.items.len().saturating_sub(self.visible)) } else { self.offset.saturating_sub(1) };
    }
}

impl Chat {
    pub(super) fn save_draft(&self) -> Effect {
        let session = self.meta.id;
        let current = &self.editor.draft;
        let save = || Effect::SaveDraft { session, draft: current.clone() };
        if self.outbox.awaiting_slash {
            return save();
        }
        let (operation, stored) = if let Some((item, revision)) = &self.outbox.taking {
            if current.revision < *revision {
                return save();
            }
            let mut draft = item.draft.clone();
            merge_input(&mut draft, current);
            (DraftOperation::Take(item.message.clone()), draft)
        } else {
            let (message, revision, text, attachments) = if let Some(item) = &self.outbox.adding {
                (&item.message, item.draft.revision, item.draft.text.as_str(), &item.draft.attachments)
            } else if let Some(p) = &self.pending {
                (&p.message, p.draft_revision, p.text.as_ref(), &p.attachments)
            } else {
                return save();
            };
            if revision == 0 || current.revision <= revision || !current.text.starts_with(text) || !current.attachments.starts_with(attachments) {
                return save();
            }
            let draft = Draft { text: current.text[text.len()..].to_owned(), attachments: current.attachments[attachments.len()..].to_vec(), cursor: current.cursor.saturating_sub(text.len()), revision: current.revision, ..Default::default() };
            (DraftOperation::Submit(message.clone()), draft)
        };
        Effect::SavePendingDraft { session, operation, stored, fallback: current.clone() }
    }

    pub(super) fn submission_result(&mut self, message: NativeId, stored: bool) {
        if !stored && self.outbox.taking.as_ref().is_some_and(|(item, _)| item.message == message) {
            self.outbox.taking = None;
        } else if self.outbox.adding.as_ref().is_some_and(|item| item.message == message) {
            if let Some(item) = self.outbox.adding.take().filter(|item| stored && item.draft.revision != 0) {
                self.editor.recorded(item.draft.revision, &item.draft.text, &item.draft.attachments);
            }
        } else if self.pending.as_ref().is_some_and(|p| p.message == message) {
            if self.outbox.awaiting_slash && stored {
                return;
            }
            self.outbox.awaiting_slash = false;
            if let Some(p) = self.pending.take().filter(|p| stored && p.draft_revision != 0) {
                self.queued = Some((message, p.draft_revision));
                self.editor.recorded(p.draft_revision, &p.text, &p.attachments);
            }
        }
    }

    pub(super) fn take_draft(&mut self, mut draft: Draft) {
        self.outbox.taking = None;
        let current = &self.editor.draft;
        let changed = current.revision >= draft.revision;
        if changed {
            merge_input(&mut draft, current);
        }
        self.editor = Editor::from_draft(draft);
        if changed {
            self.editor.due = Some(Instant::now());
        }
    }
}

fn merge_input(draft: &mut Draft, current: &Draft) {
    if !current.text.is_empty() {
        if !draft.text.is_empty() {
            draft.text.push('\n');
        }
        draft.cursor = draft.text.len() + current.cursor;
        draft.text.push_str(&current.text);
    }
    draft.attachments.extend_from_slice(&current.attachments);
    draft.revision = current.revision.saturating_add(1);
}

impl App {
    pub(super) fn queue_action(&mut self, id: SessionId, message: NativeId, action: QueueAction) {
        let Some(c) = self.chats.get_mut(&id).filter(|c| !c.outbox.state.busy && c.outbox.taking.is_none()) else { return };
        let Some(item) = c.outbox.state.items.iter().find(|i| i.message == message) else { return };
        if let QueueAction::Take(revision) = action {
            let draft = &c.editor.draft;
            if c.attaching > 0 {
                self.error(self.lang().t(L::WaitAttachments));
                return;
            }
            if !draft.text.is_empty() || !draft.attachments.is_empty() {
                self.error(self.lang().t(L::QueueEmpty));
                return;
            }
            if revision != draft.revision.saturating_add(1) {
                self.error(if self.lang().0 { "Черновик изменился. Выберите сообщение в очереди заново." } else { "The draft changed. Select the queued message again." });
                return;
            }
            if c.pending.is_some() || c.outbox.adding.is_some() {
                self.error(if self.lang().0 { "Дождитесь отправки или добавления сообщения в очередь перед правкой." } else { "Wait for the message to be sent or queued before editing." });
                return;
            }
            c.outbox.taking = Some((item.clone(), revision));
        }
        if action == QueueAction::Continue && !self.settings.enabled(c.meta.provider) {
            return;
        }
        if action == QueueAction::Continue && !c.opened {
            let open = c.meta.external_id.clone().map_or_else(|| Open::New { wanted: NativeId::unique() }, Open::Resume);
            self.effects.push(Effect::OpenSession { meta: c.meta.clone(), open });
            c.opened = true;
        }
        if matches!(action, QueueAction::Take(_)) {
            self.focus_field(Field::Composer(id));
        }
        self.effects.push(Effect::Queue { session: id, message, action });
    }
}

fn heading(pause: Option<QueuePause>) -> L {
    match pause {
        None => L::QueueTitle,
        Some(QueuePause::Restart) => L::QueueRestart,
        Some(QueuePause::Stop) => L::QueueStop,
        Some(QueuePause::Error) => L::QueueError,
        Some(QueuePause::Rejected) => L::QueueReject,
        Some(QueuePause::Connection) => L::QueueLost,
        Some(QueuePause::Settings) => L::QueueSettings,
        Some(QueuePause::Archive) => L::QueueArchive,
        Some(QueuePause::Approval) => L::QueueApproval,
        Some(QueuePause::Storage) => L::QueueStorage,
        Some(QueuePause::ChangedTurn) => L::QueueChanged,
    }
}

pub(super) fn draw<B: TextBackend>(ui: &mut Ui<'_, B>, surface: &mut Surface, c: &mut Chat, enabled: bool, r: Rect) -> f32 {
    let q = &mut c.outbox;
    let count = q.state.items.len();
    if count == 0 {
        return r.bottom();
    }
    let p = ui.palette;
    let k = ui.scale;
    let l = Lang(ui.russian);
    let id = c.meta.id;
    let row = 26. * k;
    q.visible = (((r.h - 80. * k) / row) as usize).clamp(1, 3).min(count);
    q.offset = q.offset.min(count - q.visible);
    let h = (q.visible + 1) as f32 * row;
    let y = r.bottom() - h - 4. * k;
    q.area = Rect::new(r.x, y, r.w, h);
    let mut end = r.right();
    if enabled && q.state.pause.is_some() && !c.meta.archived && c.status.turn.is_none() && c.status.approvals.is_empty() && !q.state.busy {
        let name = l.t(L::QueueContinue);
        let width = (ui.measure(name, Style::Control) + 14. * k).min(r.w * 0.43);
        end -= width;
        let b = Rect::new(end, y, width, row);
        ui.gfx.dl.round_rect(b.inset(0., 2. * k), p.input, 6. * k);
        surface.button(ui, b, Action::Queue(id, q.state.items[0].message.clone(), QueueAction::Continue), name, name);
    }
    for (down, visible, label, glyph) in [(true, q.offset + q.visible < count, L::QueueLater, "⌄"), (false, q.offset > 0, L::QueueEarlier, "⌃")] {
        if visible {
            end -= row;
            surface.button(ui, Rect::new(end, y, row, row), Action::ScrollQueue(id, down), l.t(label), glyph);
        }
    }
    let label = format!("{} · {count}", l.t(heading(q.state.pause)));
    let title = Rect::new(r.x + 5. * k, y, (end - r.x - 7. * k).max(0.), row);
    ui.label(title, &label, Style::Caption, if q.state.pause.is_some() { p.amber } else { p.secondary });
    surface.tree.nodes.push(Node::new(id.0 ^ 0x3200000000000000, Some(surface.parent), Role::Text, label, title));
    for (index, item) in q.state.items.iter().enumerate().skip(q.offset).take(q.visible) {
        let y = y + row * (index - q.offset + 1) as f32;
        let d = &item.draft;
        let line = d.text[..d.text.floor_char_boundary(256.min(d.text.len()))].lines().next().unwrap_or_default();
        let name = format!("{} · {}", index + 1, if line.is_empty() && !d.attachments.is_empty() { l.t(L::Attachments) } else { line });
        let mut right = r.right();
        let area = Rect::new(r.x, y, r.w, row);
        ui.gfx.dl.rect(Rect::new(r.x, y, r.w, k), p.border);
        if !q.state.busy {
            for (action, show, label, glyph) in [(QueueAction::Remove, true, L::QueueRemove, "×"), (QueueAction::Down, index + 1 < count, L::QueueDown, "↓"), (QueueAction::Up, index > 0, L::QueueUp, "↑")] {
                if show {
                    right -= row;
                    surface.button(ui, Rect::new(right, y, row, row), Action::Queue(id, item.message.clone(), action), &format!("{} · {name}", l.t(label)), glyph);
                }
            }
        }
        if !d.attachments.is_empty() {
            let files = format!("+{}", d.attachments.len());
            right -= 36. * k;
            paint::center(ui, Rect::new(right, y, 36. * k, row), &files, Style::Caption, p.secondary);
        }
        let text = Rect::new(area.x, y, (right - area.x).max(0.), row);
        if !q.state.busy {
            if ui.hovered(text) {
                ui.gfx.dl.round_rect(text.inset(k, k), p.hover, 5. * k);
            }
            let edit = format!("{} · {name} · {} {}", l.t(L::QueueEdit), l.t(L::Attachments), d.attachments.len());
            surface.put(text, Action::Queue(id, item.message.clone(), QueueAction::Take(c.editor.draft.revision.saturating_add(1))), Role::Button, &edit);
        }
        let mut label = text.inset(5. * k, 0.);
        if !q.state.busy {
            let x = text.right() - 19. * k;
            let y = text.y + 7. * k;
            let pencil = [(0., 12.), (1., 8.), (9., 0.), (12., 3.), (4., 11.), (0., 12.)].map(|(dx, dy)| (x + dx * k, y + dy * k));
            ui.gfx.dl.polyline(&pencil, 1.2 * k, p.secondary);
            label.w = (label.w - 21. * k).max(0.);
        }
        ui.label(label, &name, Style::Control, p.text);
    }
    y
}
