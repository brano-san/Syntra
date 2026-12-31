use super::*;

pub(super) struct Preview {
    key: NativeId,
    files: bool,
    anchor: Rect,
    pages: Vec<usize>,
    next: Option<usize>,
}

impl Preview {
    fn page(&mut self, down: bool) -> bool {
        if down {
            if let Some(next) = self.next.take() {
                self.pages.push(next);
                return true;
            }
        } else if self.pages.len() > 1 {
            self.pages.pop();
            return true;
        }
        false
    }
}

impl PanelState {
    pub(in crate::app) fn scroll_preview(&mut self, x: f32, y: f32, down: bool) -> bool {
        self.preview.as_mut().filter(|p| p.anchor.contains(x, y)).is_some_and(|p| p.page(down))
    }

    pub(super) fn page(&mut self, key: &NativeId, down: bool) {
        if let Some(p) = self.preview.as_mut().filter(|p| p.key == *key) {
            p.page(down);
        }
    }
}

impl App {
    pub(in crate::app) fn queue_preview<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) -> bool {
        if self.popup.is_some() || self.capture.is_some() {
            return false;
        }
        let keyboard = self.surface.tree.focus.filter(|_| matches!(self.focused, Some(Action::Queue(_, _, QueueAction::Edit) | Action::QueueFiles(..))));
        let hit = self.pointer.and_then(|(x, y)| self.surface.hits.at(x, y)).map(|h| self.surface.actions[h.action].0).filter(|id| self.hover_id == Some(*id));
        let Some((node, action, _)) = self.surface.actions.iter().find(|(node, _, _)| Some(*node) == keyboard.or(hit)) else { return false };
        let (id, key, files) = match action {
            Action::Queue(id, key, QueueAction::Edit) => (*id, key, false),
            Action::QueueFiles(id, key) => (*id, key, true),
            _ => return false,
        };
        let Some(anchor) = self.surface.tree.nodes.iter().find(|n| n.id == *node).map(|n| n.bounds) else { return false };
        if keyboard.is_none() {
            let delay = Duration::from_millis(380);
            let elapsed = ui.now.saturating_duration_since(self.hover_since);
            if elapsed < delay {
                ui.wake_in(delay - elapsed);
                return true;
            }
        }
        let Some(q) = self.chats.get_mut(&id).map(|c| &mut c.outbox) else { return false };
        let Some(item) = q.state.items.iter().find(|i| i.message == *key) else { return false };
        if !files && !q.motion.truncated(key) {
            q.preview = None;
            return false;
        }
        if q.preview.as_ref().is_some_and(|p| p.key != *key || p.files != files) {
            q.preview = None;
        }
        let preview = q.preview.get_or_insert_with(|| Preview { key: key.clone(), files, anchor, pages: vec![0], next: None });
        preview.anchor = anchor;
        let attachments;
        let text = if files || item.draft.text.is_empty() {
            attachments = item.draft.attachments.iter().map(|a| a.source.path.as_ref()).collect::<Vec<&str>>().join("\n");
            attachments.as_str()
        } else {
            item.draft.text.as_str()
        };
        let (k, p) = (ui.scale, ui.palette);
        let width = (self.size.w - 44. * k).clamp(20. * k, 510. * k);
        let line = ui.line_height(Style::Control);
        let limit = (((anchor.y.max(self.size.h - anchor.bottom()) - 66. * k) / line) as usize).clamp(1, 12);
        let mut lines = Vec::with_capacity(limit);
        let mut cursor = preview.pages.last().copied().filter(|at| text.is_char_boundary(*at)).unwrap_or_default();
        while cursor < text.len() && lines.len() < limit {
            let rest = &text[cursor..];
            let window = &rest[..rest.floor_char_boundary(2048.min(rest.len()))];
            let (part, _) = paint::wrap_line(ui, window, width, Style::Control);
            lines.push(part);
            cursor += part.len();
            if text[cursor..].starts_with("\r\n") {
                cursor += 2
            } else if text[cursor..].starts_with('\n') {
                cursor += 1
            } else if part.is_empty() {
                break;
            }
        }
        preview.next = (cursor < text.len()).then_some(cursor);
        let more = preview.next.is_some() || preview.pages.len() > 1;
        let hint = ui.say("PgUp / PgDn · Scroll for more", "PgUp / PgDn · Прокрутка");
        let longest = lines.iter().map(|s| ui.measure(s, Style::Control)).fold(0., f32::max);
        let w = longest.max(if more { ui.measure(hint, Style::Caption) } else { 0. }).min(width) + 24. * k;
        let h = line * (lines.len() + usize::from(more)) as f32 + 16. * k;
        let x = anchor.x.min(self.size.w - w - 6. * k).max(0.);
        let y = if anchor.y > h + 8. * k { anchor.y - h - 5. * k } else { (anchor.bottom() + 5. * k).min(self.size.h - h - 4. * k).max(0.) };
        let bounds = Rect::new(x, y, w, h);
        ui.gfx.dl.shadow(bounds, p.shadow, 7. * k, 10. * k);
        ui.gfx.dl.round_rect(bounds, p.input, 7. * k);
        ui.gfx.dl.outline(bounds, p.outline, 7. * k, k);
        let row = |i: usize| Rect::new(x + 12. * k, y + 8. * k + line * i as f32, w - 23. * k, line);
        for (i, s) in lines.iter().enumerate() {
            ui.label(row(i), s, Style::Control, p.text);
        }
        if more {
            ui.label(row(lines.len()), hint, Style::Caption, p.secondary);
        }
        let label = lines.join("\n");
        self.surface.node(id.0 ^ 0x3300000000000000, Some(self.surface.parent), Role::Text, &label, bounds);
        true
    }
}
