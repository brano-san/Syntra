use super::*;
use list::STATES;

impl List {
    pub(in crate::app) fn focus_search(&mut self) {
        self.show = true;
        self.menu = None;
        self.focus = Some(Op::Search);
    }

    pub(in crate::app) fn focus_rows(&mut self) {
        self.focus = None;
    }

    pub(in crate::app) fn control(&self, field: u64) -> Option<Action> {
        self.menu.as_ref().or(self.focus.as_ref()).map(|op| match op {
            Op::Search => A::Field(Field::Dialog(field)),
            _ => A::WorkerControl(op.clone()),
        })
    }

    pub(super) fn choices(&self) -> Vec<Op> {
        let mut choices = vec![Op::Type(None), Op::Type(Some(WorkerKind::Agent)), Op::Type(Some(WorkerKind::Task)), Op::Status(None)];
        choices.extend(STATES.into_iter().filter(|s| self.entries.iter().any(|e| e.state == *s) || self.states.contains(s)).map(|s| Op::Status(Some(s))));
        choices.push(Op::Reset);
        choices
    }
}

fn next(n: usize, index: Option<usize>, back: bool) -> usize {
    match (back, index) {
        (true, None | Some(0)) => n - 1,
        (true, Some(i)) => i - 1,
        (false, None) => 0,
        (false, Some(i)) => (i + 1) % n,
    }
}

impl Popup {
    fn move_worker_focus(&mut self, k: Key, back: bool) {
        let list = &mut self.worker_list;
        if let Some(selected) = &list.menu {
            let choices = list.choices();
            let index = next(choices.len(), choices.iter().position(|op| op == selected), back);
            list.menu = Some(choices[index].clone());
            list.menu_reveal = true;
            return;
        }
        let tab = k == Key::Tab;
        let mut controls = vec![];
        if tab && list.toolbar() {
            controls.push(Op::Search);
            if !self.editor.draft.text.is_empty() {
                controls.push(Op::Clear)
            }
            controls.push(Op::Filter);
            if self.entries.is_empty() && list.active() {
                controls.push(Op::Reset);
            }
        }
        let current = list.focus.as_ref().and_then(|op| controls.iter().position(|c| c == op));
        let mut rows = Vec::new();
        for (i, row) in self.entries.iter().enumerate() {
            if matches!(row.action, A::Stream(_, Some(_))) || tab && row.action != A::Disabled {
                rows.push((i, None));
                if tab {
                    if let A::Stream(_, Some(id)) = &row.action {
                        if let Some(e) = list.get(id).filter(|e| e.command.is_some()) {
                            rows.push((i, Some(Op::Copy(e.run.clone()))));
                            rows.push((i, Some(Op::Inspect(e.run.clone()))));
                        }
                    }
                }
            }
        }
        let n = controls.len() + rows.len();
        if n == 0 {
            return;
        }
        let current = current.or_else(|| rows.iter().position(|(i, f)| *i == self.selected && list.focus == *f).map(|i| i + controls.len()));
        let mut index = next(n, current, back);
        if matches!(k, Key::PageUp | Key::PageDown) {
            index = if back { current.unwrap_or(n).saturating_sub(8) } else { (current.unwrap_or(0) + 8).min(n - 1) };
        }
        if index < controls.len() {
            list.focus = Some(controls[index].clone());
        } else {
            (self.selected, list.focus) = rows[index - controls.len()].clone();
            self.reveal = true;
        }
    }
}

impl App {
    pub(in crate::app) fn update_workers(&self, p: &mut Popup, reset: bool) {
        let previous = p.entries.get(p.selected).map(|row| row.action.clone());
        let target = match &previous {
            Some(A::Stream(_, Some(id))) => p.worker_list.get(id).map(|e| e.run.clone()),
            Some(A::StopGroup(_, _, _, runs)) => runs.first().cloned(),
            _ => None,
        };
        if reset {
            p.worker_list.filtered_closed.fill(false);
            p.worker_list.initialized = false;
            p.worker_list.anchor = None;
            p.scroll.halt();
        }
        if p.workers_changed {
            if !reset && p.scroll.offset() > 0. && !p.reveal {
                p.worker_list.anchor = p.worker_list.anchor_at(&p.entries, p.scroll.offset());
            }
            if !p.worker_list.active() && !p.worker_list.explicit {
                let before = p.kind.clone();
                self.expand_finished(p, previous.as_ref());
                if before != p.kind {
                    p.worker_list.initialized = false;
                }
            }
            self.index_workers(p);
            p.workers_changed = false;
        } else {
            p.worker_list.refilter(&p.editor.draft.text);
        }
        let rows = p.worker_list.rows(
            match p.kind {
                Panel::Workers(id, _) => id,
                _ => return,
            },
            self.lang(),
        );
        let first = || rows.iter().position(|r| matches!(r.action, A::Stream(..)));
        let index = if reset {
            p.scroll.jump(0.);
            p.reveal = false;
            first()
        } else {
            let valid = target.as_ref().is_none_or(|run| p.worker_list.get(&run.id).is_some_and(|e| e.run == *run && e.matched));
            if valid {
                rows.iter().position(|r| Some(&r.action) == previous.as_ref() && r.action != A::Disabled).or_else(|| {
                    let run = target.as_ref()?;
                    rows.iter().position(|r| matches!(&r.action,A::Stream(_,Some(id)) if *id==run.id))
                })
            } else {
                None
            }
        };
        if index.is_none() && matches!(p.worker_list.focus, Some(Op::Copy(_) | Op::Inspect(_))) {
            p.worker_list.focus = None;
        }
        p.selected = index.unwrap_or(rows.len());
        p.worker_list.layout = Default::default();
        p.entries = rows;
    }

    pub(in crate::app) fn refresh_worker_search(&mut self) {
        let Some(mut p) = self.popup.take() else { return };
        self.update_workers(&mut p, true);
        self.popup = Some(p);
        self.hover = None;
        self.hover_id = None;
    }

    pub(in crate::app) fn worker_action(&mut self, a: &Action, r: Rect, cx: &mut dyn WindowCx) -> bool {
        let Some(p) = self.popup.as_ref() else { return matches!(a, A::WorkerControl(_)) };
        if matches!(p.kind, Panel::Confirm(..)) && *a == A::Dismiss && p.worker_list.parent.is_some() {
            if let Some(mut parent) = self.popup.take().and_then(|p| p.worker_list.parent) {
                parent.workers_changed = true;
                self.popup = Some(*parent)
            }
            return true;
        }
        let Panel::Workers(session, _) = p.kind else { return matches!(a, A::WorkerControl(_)) };
        if let A::Open(panel @ Panel::Confirm(id, _, _, _)) = a {
            if session == *id && !p.workers_changed && p.entries.iter().any(|e| e.action == *a) {
                let anchor = p.anchor;
                let parent = self.popup.take();
                self.show(panel.clone(), anchor);
                if let Some(p) = &mut self.popup {
                    p.worker_list.parent = parent.map(Box::new);
                }
            }
            return true;
        }
        if matches!(a, A::StopGroup(..)) && p.workers_changed {
            return true;
        }
        if let A::Stream(id, Some(child)) = a {
            return session != *id || !p.worker_list.get(child).is_some_and(|e| e.matched && self.chats.get(id).and_then(|c| c.workers.get(child)).is_some_and(|w| w.run == e.run.run));
        }
        let Some(mut p) = self.popup.take() else { return false };
        let list = &mut p.worker_list;
        match a {
            A::WorkerControl(op) => {
                let mut filter = false;
                match op {
                    Op::Fold { kind, active } => {
                        let slot = section_index(*kind, *active);
                        let Some(index) = p.entries.iter().position(|row| row.action == *a) else {
                            self.popup = Some(p);
                            return true;
                        };
                        let open = list.expanded(slot);
                        if list.active() {
                            list.filtered_closed[slot] = open;
                        } else {
                            list.open[slot] = Some(!open);
                            list.explicit |= !active;
                        }
                        list.closing[slot].clear();
                        if open {
                            list.closing[slot].extend(p.entries[index + 1..].iter().take_while(|r| !matches!(r.action, A::WorkerControl(Op::Fold { .. }))).filter(|r| matches!(r.decor, Decor::Worker { .. })).cloned());
                        }
                        list.focus = None;
                        p.selected = index;
                        self.update_workers(&mut p, false);
                        p.reveal = true;
                    }
                    Op::Search => {
                        list.focus_search();
                        p.editor.select_all();
                    }
                    Op::Filter | Op::Dismiss => {
                        list.focus = Some(Op::Filter);
                        list.menu = if *op == Op::Filter && list.menu.is_none() { Some(Op::Type(list.kind)) } else { None };
                        list.menu_scroll.jump(0.);
                        list.menu_reveal = true;
                    }
                    Op::Clear | Op::Reset => {
                        if *op == Op::Reset {
                            list.kind = None;
                            list.states.clear();
                        }
                        p.editor = Editor::from_draft(Draft::default());
                        list.focus_search();
                        filter = true;
                    }
                    Op::Type(kind) => {
                        list.kind = *kind;
                        list.menu = Some(op.clone());
                        filter = true;
                    }
                    Op::Status(state) => {
                        if let Some(state) = state {
                            if !list.states.remove(state) {
                                list.states.insert(*state);
                            }
                        } else {
                            list.states.clear()
                        }
                        list.menu = Some(op.clone());
                        filter = true;
                    }
                    Op::Inspect(run) | Op::Copy(run) => {
                        let source = self.chats.get(&session).filter(|c| c.workers.get(&run.id).is_some_and(|w| w.run == run.run));
                        if let Some((e, chat)) = list.get(&run.id).filter(|e| e.run == *run && e.matched && !p.workers_changed).zip(source) {
                            let Some(cmd) = e.command.as_deref() else {
                                self.popup = Some(p);
                                return true;
                            };
                            if matches!(op, Op::Inspect(_)) {
                                use crate::transcript::{Content, ContentType};
                                let title = match (self.lang().0, e.raw_command) {
                                    (true, true) => "Команда",
                                    (true, false) => "Текст задачи",
                                    (false, true) => "Command",
                                    (false, false) => "Task text",
                                };
                                let block = Content { kind: ContentType::Code(title.into()), source: Arc::from(cmd), files: vec![], position: 0, partial: false, pages: None };
                                let root = chat.meta.root.clone();
                                p.workers_changed = true;
                                self.popup = Some(p);
                                self.open_content(block, root);
                                return true;
                            }
                            if cx.set_clipboard_text(cmd) {
                                cx.announce(self.lang().t(L::Copied), false);
                                self.copy_source = None;
                                self.copied = Some((r, Instant::now()));
                            } else {
                                self.error(self.lang().t(L::Clipboard))
                            }
                        }
                    }
                }
                if filter {
                    self.update_workers(&mut p, true);
                }
            }
            _ => {
                self.popup = Some(p);
                return false;
            }
        }
        self.hover = None;
        self.hover_id = None;
        self.popup = Some(p);
        true
    }

    pub(in crate::app) fn worker_key(&mut self, k: Key, m: Mods, repeat: bool, cx: &mut dyn WindowCx) -> bool {
        use Key::*;
        let Some(p) = &mut self.popup else { return false };
        if matches!(p.kind, Panel::Confirm(..)) && p.worker_list.parent.is_some() && k == Escape {
            self.run(A::Dismiss, Rect::default(), cx);
            return true;
        }
        if !matches!(p.kind, Panel::Workers(..)) {
            return false;
        }
        let menu = p.worker_list.menu.is_some();
        let action = match k {
            Char('f') if m.ctrl && !m.alt => A::WorkerControl(Op::Search),
            Escape if menu => A::WorkerControl(Op::Dismiss),
            Escape if !p.editor.preedit.text.is_empty() => {
                p.editor.preedit = Preedit::default();
                return true;
            }
            Escape if !p.editor.draft.text.is_empty() => A::WorkerControl(Op::Clear),
            Escape => A::Dismiss,
            Up | Down | Tab | PageDown | PageUp => {
                self.tabbed = true;
                p.move_worker_focus(k, matches!(k, Up | PageUp) || k == Tab && m.shift);
                return true;
            }
            Enter | Space if k != Space || !p.editable() => {
                if repeat || !p.editor.preedit.text.is_empty() {
                    return true;
                }
                if let Some(op) = p.worker_list.menu.as_ref().or(p.worker_list.focus.as_ref()).filter(|op| **op != Op::Search) {
                    A::WorkerControl(op.clone())
                } else if let Some(item) = p.entries.get(p.selected).filter(|e| !p.editable() || matches!(e.action, A::Stream(..))) {
                    item.action.clone()
                } else if p.entries.is_empty() && p.worker_list.active() && !p.editable() {
                    A::WorkerControl(Op::Reset)
                } else {
                    return true;
                }
            }
            _ => return menu,
        };
        if !repeat {
            self.run(action, Rect::default(), cx);
        }
        true
    }
}
