use super::*;

pub(super) struct Preview {
    key: NativeId,
    files: bool,
    anchor: Rect,
    layout: (f32, f32),
    lines: Vec<Range<usize>>,
    cursor: usize,
    scroll: Scroller,
}

impl Preview {
    fn wrap<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, text: &str, width: f32, line: f32, limit: usize) {
        if self.layout != (width, line) {
            self.layout = (width, line);
            self.lines.clear();
            self.cursor = 0;
        }
        let wanted = (self.scroll.offset() / line) as usize + 3 * limit;
        while self.cursor < text.len() && self.lines.len() < wanted {
            let Some(rest) = text.get(self.cursor..) else { break };
            let window = &rest[..rest.floor_char_boundary(2048.min(rest.len()))];
            let (part, _) = paint::wrap_line(ui, window, width, Style::Control);
            self.lines.push(self.cursor..self.cursor + part.len());
            self.cursor += part.len();
            let rest = &rest[part.len()..];
            if rest.starts_with("\r\n") {
                self.cursor += 2
            } else if rest.starts_with('\n') {
                self.cursor += 1
            } else if part.is_empty() {
                self.cursor = text.len();
            }
        }
    }
}

impl PanelState {
    pub(in crate::app) fn wheel_preview(&mut self, x: f32, y: f32, wheel: Wheel) -> bool {
        !self.scroll.moving() && self.preview.as_mut().filter(|p| p.anchor.contains(x, y)).is_some_and(|p| p.scroll.wheel(wheel))
    }

    pub(super) fn page(&mut self, key: &NativeId, down: bool) {
        if let Some(p) = self.preview.as_mut().filter(|p| p.key == *key) {
            p.scroll.page(down);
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
        let preview = q.preview.get_or_insert_with(|| Preview { key: key.clone(), files, anchor, layout: (0., 0.), lines: Vec::new(), cursor: 0, scroll: Scroller::default() });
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
        preview.wrap(ui, text, width, line, limit);
        let rows = preview.lines.len().min(limit);
        let more = preview.lines.len() > limit;
        let scrolled = preview.scroll.frame(ui, line * preview.lines.len() as f32, line * rows as f32);
        let first = (scrolled / line) as usize;
        let lines = preview.lines.iter().skip(first).take(rows + 1).filter_map(|range| text.get(range.clone())).collect::<Vec<_>>();
        let hint = ui.say("PgUp / PgDn · Scroll for more", "PgUp / PgDn · Прокрутка");
        let w = if more { width } else { lines.iter().map(|s| ui.measure(s, Style::Control)).fold(0., f32::max).min(width) } + 24. * k;
        let h = line * (rows + usize::from(more)) as f32 + 16. * k;
        let x = anchor.x.min(self.size.w - w - 6. * k).max(0.);
        let y = if anchor.y > h + 8. * k { anchor.y - h - 5. * k } else { (anchor.bottom() + 5. * k).min(self.size.h - h - 4. * k).max(0.) };
        let bounds = Rect::new(x, y, w, h);
        ui.gfx.dl.shadow(bounds, p.shadow, 7. * k, 10. * k);
        ui.gfx.dl.round_rect(bounds, p.input, 7. * k);
        ui.gfx.dl.outline(bounds, p.outline, 7. * k, k);
        let row = |i: usize| Rect::new(x + 12. * k, y + 8. * k + line * i as f32, w - 23. * k, line);
        let start = ui.gfx.dl.instances.len();
        let lead = scrolled - first as f32 * line;
        for (i, s) in lines.iter().enumerate() {
            let at = row(i);
            ui.label(Rect { y: at.y - lead, ..at }, s, Style::Control, p.text);
        }
        ui.gfx.dl.confine(start, Rect { h: line * rows as f32, ..row(0) });
        if more {
            ui.label(row(rows), hint, Style::Caption, p.secondary);
        }
        let label = lines.join("\n");
        self.surface.node(id.0 ^ 0x3300000000000000, Some(self.surface.parent), Role::Text, &label, bounds);
        true
    }
}
