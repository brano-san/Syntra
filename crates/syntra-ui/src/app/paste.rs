use super::*;

const WAITING_STEPS: usize = 256;
const WAITING_BYTES: usize = 64 * 1024;

pub(super) struct Recipient {
    session: SessionId,
    connection: Option<ConnectionId>,
    turn: Option<NativeId>,
}

impl Recipient {
    fn still(&self, now: &Self) -> bool {
        self.session == now.session && self.turn == now.turn && (self.connection.is_none() || self.connection == now.connection)
    }
    fn live(self) -> Option<(ConnectionId, NativeId)> {
        Some((self.connection?, self.turn?))
    }
}

pub(super) enum Step {
    Key(Key, Mods),
    Text(String),
    Newline,
    Normal,
    Enter(Mods, Option<Recipient>),
}

pub(super) struct Paste {
    request: u64,
    field: Field,
    steps: Vec<Step>,
    bytes: usize,
}

impl Paste {
    pub(super) fn new(request: u64, field: Field) -> Self {
        Self { request, field, steps: Vec::new(), bytes: 0 }
    }
    fn full(&self) -> bool {
        self.steps.len() >= WAITING_STEPS || self.bytes >= WAITING_BYTES
    }
}

impl App {
    fn command_target(&self, field: Field) -> Option<Recipient> {
        let id = match field {
            Field::Composer(id) | Field::Side(id) | Field::Queue(id, _) => id,
            Field::Dialog(_) => self.current()?,
        };
        let status = &self.chats.get(&id)?.status;
        Some(Recipient { session: id, connection: status.connection, turn: status.turn.as_ref().map(|t| t.id.clone()) })
    }

    pub(super) fn breaks_line(&self, field: Field, mods: Mods) -> bool {
        match field {
            Field::Composer(_) => self.settings.enter_sends == mods.shift,
            Field::Side(_) | Field::Queue(..) => mods.shift,
            Field::Dialog(_) => mods.shift && self.popup.as_ref().is_some_and(|p| matches!(p.kind, Panel::Context(_) | Panel::Transfer(_) | Panel::Turn(_))),
        }
    }

    pub(super) fn wait_for_paste(&mut self, field: Field, step: impl FnOnce() -> Step) -> bool {
        let Some(paste) = self.pastes.iter_mut().find(|p| p.field == field) else { return false };
        let step = step();
        if let Step::Text(text) = &step {
            paste.bytes += text.len();
        }
        paste.steps.push(step);
        true
    }

    pub(super) fn waiting_key(&mut self, key: Key, mods: Mods, repeat: bool) -> bool {
        let Some(field) = self.field() else { return false };
        let Some(paste) = self.pastes.iter().find(|p| p.field == field) else { return false };
        let step = match key {
            Key::Enter => {
                let target = self.command_target(field);
                let steers = mods.ctrl && matches!(field, Field::Composer(_)) && target.as_ref().is_some_and(|t| t.connection.is_some() && t.turn.is_some());
                if self.breaks_line(field, mods) && !steers {
                    Step::Newline
                } else if repeat {
                    return true;
                } else {
                    Step::Enter(mods, target)
                }
            }
            Key::Escape => {
                let Field::Composer(id) = field else { return false };
                let typed = paste.steps.iter().any(|s| matches!(s, Step::Text(_)));
                let vim = self.settings.codex_ui.vim && self.chats.get(&id).is_some_and(|c| c.meta.provider == ProviderKind::Codex && c.editor.preedit.text.is_empty() && (!c.vim_normal || typed));
                if !vim {
                    return false;
                }
                Step::Normal
            }
            Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Tab if matches!(field, Field::Dialog(_)) => Step::Key(key, mods),
            Key::Up | Key::Down if self.suggestions.is_some() => Step::Key(key, mods),
            Key::Tab if self.suggestions.is_some() => return true,
            _ => return false,
        };
        self.wait_for_paste(field, || step)
    }

    pub(super) fn waiting_steps(&mut self, request: u64) -> Option<Vec<Step>> {
        let index = self.pastes.iter().position(|p| p.request == request)?;
        Some(self.pastes.remove(index).steps)
    }

    pub(super) fn release_pastes(&mut self, event: &Event, cx: &mut dyn WindowCx) {
        let closing = matches!(event, Event::CloseRequested | Event::SessionEnding);
        while let Some(index) = self.pastes.iter().position(|p| closing || p.full()) {
            let paste = self.pastes.remove(index);
            self.requests.remove(&paste.request);
            self.resume_steps(paste.field, paste.steps, false, true, cx);
        }
    }

    pub(super) fn resume_steps(&mut self, field: Field, steps: Vec<Step>, landed: bool, empty: bool, cx: &mut dyn WindowCx) {
        let mut notice = None;
        for step in steps {
            if self.editor(field).is_none() {
                return;
            }
            match step {
                Step::Key(key, mods) if matches!(field, Field::Dialog(_)) => {
                    if self.field() == Some(field) {
                        self.key(key, mods, false, cx)
                    }
                }
                Step::Key(key, mods) => self.edit_key(field, key, mods, cx),
                Step::Text(text) => {
                    if !self.wait_for_paste(field, || Step::Text(text.clone())) && !self.vim_text(field, &text, cx) {
                        self.insert(field, &text, true)
                    }
                }
                Step::Newline => {
                    if !self.wait_for_paste(field, || Step::Newline) {
                        self.insert(field, "\n", false)
                    }
                }
                Step::Normal => {
                    if !self.wait_for_paste(field, || Step::Normal) {
                        self.vim_escape(field);
                    }
                }
                Step::Enter(..) if !landed => {
                    if empty {
                        notice = Some(if self.lang().0 {
                            "Вставить из буфера обмена не удалось. Проверьте текст и нажмите Enter ещё раз."
                        } else {
                            "Nothing was pasted from the clipboard. Check the text and press Enter again."
                        });
                    }
                }
                Step::Enter(mods, target) => {
                    if self.pastes.iter().any(|p| p.field == field) {
                        self.wait_for_paste(field, || Step::Enter(mods, target));
                    } else if !target.as_ref().zip(self.command_target(field)).is_some_and(|(pressed, now)| pressed.still(&now)) {
                        notice = Some(if self.lang().0 {
                            "Пока выполнялась вставка, ход или подключение изменились. Проверьте текст и нажмите Enter ещё раз."
                        } else {
                            "The turn or connection changed while the clipboard was being pasted. Check the text and press Enter again."
                        });
                    } else {
                        self.resume_enter(field, mods, target, cx)
                    }
                }
            }
        }
        if let Some(notice) = notice {
            self.error(notice);
        }
    }

    fn resume_enter(&mut self, field: Field, mods: Mods, target: Option<Recipient>, cx: &mut dyn WindowCx) {
        if self.field() == Some(field) {
            self.key(Key::Enter, mods, false, cx);
            return;
        }
        match field {
            Field::Composer(id) => {
                let turn = target.filter(|_| mods.ctrl).and_then(Recipient::live);
                self.run(Action::Submit(id, turn), Rect::default(), cx)
            }
            Field::Queue(id, _) => self.finish_queue_edit(id, true),
            Field::Side(id) => self.side_action(id, side::Op::Send),
            Field::Dialog(_) => {}
        }
    }
}
