use super::*;

pub(in crate::app) struct Context<'a> {
    pub enabled: bool,
    pub steer: Option<(ConnectionId, NativeId)>,
    pub now: Option<(ConnectionId, NativeId)>,
    pub focus: Option<&'a Action>,
    pub capture: Option<&'a Capture>,
    pub ime: &'a mut Option<Rect>,
}

#[derive(Default)]
pub(super) struct Motion {
    height: Tween,
    rows: Vec<Row>,
    scrolled: f32,
    initialized: bool,
}

struct Row {
    message: NativeId,
    position: Tween,
    opacity: Tween,
    line: String,
    truncated: bool,
    last: f32,
}

impl Motion {
    pub(super) fn truncated(&self, key: &NativeId) -> bool {
        self.rows.iter().any(|r| r.message == *key && r.truncated)
    }

    fn sync(&mut self, shown: &[Arc<QueueItem>], all: &[Arc<QueueItem>], scrolled: bool) {
        for item in shown {
            if !self.rows.iter().any(|r| r.message == item.message) {
                let opacity = if scrolled { Tween::at(1.) } else { Tween::default() };
                self.rows.push(Row { message: item.message.clone(), position: Tween::default(), opacity, line: String::new(), truncated: false, last: 0. });
            }
        }
        let listed = |items: &[Arc<QueueItem>], row: &Row| items.iter().any(|i| i.message == row.message);
        if scrolled {
            self.rows.retain(|r| listed(shown, r) || !listed(all, r));
        }
        if self.rows.len() > 8 {
            self.rows.retain(|r| listed(shown, r));
        }
    }
}

#[derive(Clone, Copy)]
struct Controls<'a> {
    pressed: Option<&'a Action>,
    focus: Option<&'a Action>,
}

impl Controls<'_> {
    fn highlight<B: TextBackend>(&self, ui: &mut Ui<'_, B>, r: Rect, action: &Action, hot: bool) {
        let k = ui.scale;
        let p = ui.palette;
        let outline = r.inset(k, 2. * k);
        if self.pressed == Some(action) && hot {
            ui.gfx.dl.round_rect(outline, p.pressed, 5. * k);
            ui.gfx.dl.outline(outline, p.accent, 5. * k, k);
        } else if hot || self.focus == Some(action) {
            ui.gfx.dl.round_rect(outline, p.selected, 5. * k);
        }
        if self.focus == Some(action) {
            ui.gfx.dl.outline(outline, p.focus, 5. * k, k);
        }
    }
}

fn control<B: TextBackend>(ui: &mut Ui<'_, B>, surface: &mut Surface, rect: Rect, action: Action, name: &str) {
    if let Some(hover) = surface.feedback.hover(ui, rect, ui.hovered(rect)) {
        ui.gfx.dl.round_rect(rect.inset(ui.scale, 3. * ui.scale), hover, 5. * ui.scale);
    }
    surface.put(rect, action, Role::Button, name);
}

fn clip<B: TextBackend>(ui: &mut Ui<'_, B>, surface: &mut Surface, id: SessionId, item: &QueueItem, r: Rect) {
    let count = item.draft.attachments.len().to_string();
    let label = format!("{} · {count}", Lang(ui.russian).t(L::Attachments));
    control(ui, surface, r, Action::QueueFiles(id, item.message.clone()), &label);
    let p = ui.palette;
    let k = ui.scale;
    let x = r.x + 4. * k;
    let y = r.y + r.h / 2. - 8. * k;
    let points = [(5., 10.), (10.5, 4.5), (10.5, 3.), (9., 2.), (7.5, 2.5), (1.5, 9.), (1., 11.), (2., 13.), (4., 14.), (6., 13.5), (13., 6.), (14., 4.), (13.5, 1.5), (11.5, 0.), (9., 0.), (7., 1.), (1., 7.)];
    ui.gfx.dl.polyline(&points.map(|(dx, dy)| (x + dx * k, y + dy * k)), 1.2 * k, p.secondary);
    ui.label(Rect::new(r.x + 22. * k, r.y, r.w - 22. * k, r.h), &count, Style::Caption, p.secondary);
}

fn editor<B: TextBackend>(ui: &mut Ui<'_, B>, surface: &mut Surface, c: &mut Chat, ctx: Context<'_>, r: Rect) -> f32 {
    let id = c.meta.id;
    let q = &mut c.outbox;
    let Some(edit) = q.editing.as_mut() else { return r.bottom() };
    let (p, k, l) = (ui.palette, ui.scale, Lang(ui.russian));
    let line = ui.line_height(Style::Prose);
    let h = (r.h - 80. * k).clamp(34. * k + line, 42. * k + 3. * line).min(r.h.max(1.));
    let bounds = Rect::new(r.x, r.bottom() - h - 4. * k, r.w, h);
    let field = Field::Queue(id, edit.generation);
    let focus = ctx.focus == Some(&Action::Field(field));
    ui.gfx.dl.round_rect(bounds, p.input, 9. * k);
    ui.gfx.dl.outline(bounds, if focus { p.focus } else { p.outline }, 9. * k, k);
    let mut end = r.right() - 4. * k;
    for (save, label) in [(true, L::Save), (false, L::Cancel)] {
        let w = (ui.measure(l.t(label), Style::Control) + 16. * k).min(r.w * 0.36);
        end -= w;
        let b = Rect::new(end, bounds.y + 2. * k, w, 27. * k);
        let action = if q.state.busy || edit.saving { Action::Disabled } else { Action::QueueFinish(id, edit.generation, save) };
        if save {
            ui.gfx.dl.round_rect(b, p.pressed, 6. * k)
        }
        surface.button(ui, b, action, l.t(label), l.t(label));
    }
    if let Some(item) = q.state.items.iter().find(|i| i.message == edit.message && !i.draft.attachments.is_empty()) {
        end -= 40. * k;
        clip(ui, surface, id, item, Rect::new(end, bounds.y, 40. * k, 30. * k));
    }
    let label = ui.say("Editing queue", "Правка очереди");
    let title = Rect::new(bounds.x + 9. * k, bounds.y, (end - bounds.x - 12. * k).max(0.), 30. * k);
    ui.label(title, label, Style::Caption, p.secondary);
    let field_rect = Rect::new(r.x + 9. * k, bounds.y + 31. * k, r.w - 18. * k, (bounds.h - 35. * k).max(1.));
    if let Some(caret) = edit.editor.draw(ui, field_rect, focus, l.t(L::QueueEdit)) {
        *ctx.ime = Some(caret);
    }
    if let Some(node) = surface.put(field_rect, if edit.saving { Action::Disabled } else { Action::Field(field) }, Role::Edit, l.t(L::QueueEdit)) {
        edit.editor.describe(node, usize::MAX);
        node.show_help = true;
        node.help = Some(ui.say("Enter to save · Esc to cancel · Shift+Enter for a new line", "Enter — сохранить · Esc — отменить · Shift+Enter — новая строка").into());
    }
    q.area = Rect::default();
    bounds.y
}

fn heading_row<B: TextBackend>(ui: &mut Ui<'_, B>, surface: &mut Surface, c: &Chat, ctx: &Context<'_>, r: Rect, controls: Controls<'_>) {
    let q = &c.outbox;
    let count = q.state.items.len();
    let (p, k, l) = (ui.palette, ui.scale, Lang(ui.russian));
    let id = c.meta.id;
    let mut end = r.right();
    if let Some((item, ..)) = &q.removed {
        let name = ui.say("Undo removal", "Вернуть сообщение");
        let short = if count == 0 || r.w > 490. * k { name } else { "↶" };
        let w = ui.measure(short, Style::Control) + 14. * k;
        end -= w;
        let b = Rect::new(end, r.y, w, r.h);
        let action = if q.state.busy { Action::Disabled } else { Action::QueueUndo(id, item.message.clone()) };
        if !q.state.busy {
            controls.highlight(ui, b, &action, ui.hovered(b));
        }
        surface.button(ui, b, action, name, short);
    }
    if count == 0 {
        ui.label(Rect::new(r.x + 4. * k, r.y, (end - r.x - 4. * k).max(0.), r.h), ui.say("Removed", "Удалено"), Style::Caption, p.secondary);
        return;
    }
    if q.state.waiting {
        let name = ui.say("Stop queue", "Остановить очередь");
        let short = if r.w < 290. * k { "■" } else { l.t(L::Stop) };
        let width = ui.measure(short, Style::Control) + 14. * k;
        end -= width;
        let b = Rect::new(end, r.y, width, r.h);
        ui.gfx.dl.round_rect(b.inset(0., 2. * k), p.input, 6. * k);
        surface.button(ui, b, Action::Queue(id, q.state.items[0].message.clone(), QueueAction::Stop), name, short);
    }
    if ctx.enabled && q.state.pause.is_some() && !c.meta.archived && c.status.turn.is_none() && c.status.approvals.is_empty() && !q.state.busy {
        let name = l.t(L::QueueContinue);
        let compact = r.w < 290. * k;
        let width = if compact { 25. * k } else { ui.measure(name, Style::Control) + 14. * k };
        end -= width;
        let b = Rect::new(end, r.y, width, r.h);
        ui.gfx.dl.round_rect(b.inset(0., 2. * k), p.input, 6. * k);
        surface.button(ui, b, Action::Queue(id, q.state.items[0].message.clone(), QueueAction::Continue), name, if compact { "▶" } else { name });
    }
    if let Some((conn, turn)) = &ctx.now {
        let name = ui.say("Stop and send", "Прервать и отправить");
        let short = if r.w < 420. * k { "■↑" } else { name };
        let width = ui.measure(short, Style::Control) + 14. * k;
        end -= width;
        let b = Rect::new(end, r.y, width, r.h);
        let action = Action::Queue(id, q.state.items[0].message.clone(), QueueAction::Now(*conn, turn.clone()));
        controls.highlight(ui, b, &action, ui.hovered(b));
        surface.button(ui, b, action, name, short);
        if let Some(node) = surface.tree.nodes.last_mut().filter(|node| node.name == name) {
            node.show_help = true;
            node.help = Some(ui.say("Stop the current turn and send the first queued message", "Остановить текущий ход и отправить первое сообщение из очереди").into());
        }
    }
    if !q.collapsed {
        for (down, visible, label, glyph) in [(true, !q.scroll.at_end(), L::QueueLater, "⌄"), (false, q.scroll.offset() > 0., L::QueueEarlier, "⌃")] {
            if visible {
                end -= 24. * k;
                surface.button(ui, Rect::new(end, r.y, 24. * k, r.h), Action::ScrollQueue(id, down), l.t(label), glyph);
            }
        }
    }
    let label = format!("{} · {count}", l.t(heading(&q.state)));
    let title = Rect::new(r.x, r.y, (end - r.x - 2. * k).max(0.), r.h);
    let detail = if q.collapsed { ui.say("Expand queue", "Развернуть очередь") } else { ui.say("Collapse queue", "Свернуть очередь") };
    let help = if q.state.pause.is_some() || q.state.waiting { label.clone() } else { ui.say("Sent in order on subsequent turns", "Сообщения уйдут по порядку в следующих ходах").to_owned() };
    if let Some(node) = surface.put(title, Action::QueueFold(id), Role::Button, detail) {
        node.show_help = true;
        node.help = Some(help);
        node.expanded = Some(!q.collapsed);
    }
    surface.node(id.0 ^ 0x3200000000000000, Some(surface.parent), Role::Text, &label, title);
    let ink = if q.state.pause.is_some() || q.state.waiting { p.amber } else { p.secondary };
    let x = title.x + 6. * k;
    let y = title.y + title.h / 2.;
    for i in [-1., 0., 1.] {
        ui.gfx.dl.circle(Rect::new(x, y + (i * 4.5 - 1.) * k, 2. * k, 2. * k), ink);
        ui.gfx.dl.round_rect(Rect::new(x + 4. * k, y + (i * 4.5 - 0.7) * k, 10. * k, 1.4 * k), ink, k);
    }
    let long = l.t(heading(&q.state));
    let name = if ui.measure(long, Style::Caption) + 80. * k > title.w { l.t(L::QueueTitle) } else { long };
    let length = ui.measure(name, Style::Caption);
    let w = if title.w < length + 73. * k { 0. } else { length + 7. * k };
    if w > 0. {
        ui.label(Rect::new(x + 20. * k, r.y, w, r.h), name, Style::Caption, ink);
    }
    let badge = Rect::new(x + 20. * k + w, y - 9. * k, 23. * k, 18. * k);
    ui.gfx.dl.round_rect(badge, p.pressed, 7. * k);
    paint::center(ui, badge, &count.to_string(), Style::Caption, ink);
    let v = if q.collapsed { [(0., -4.), (4., 0.), (0., 4.)] } else { [(0., -2.), (4., 2.), (8., -2.)] };
    ui.gfx.dl.polyline(&v.map(|(dx, dy)| (badge.right() + (7. + dx) * k, y + dy * k)), 1.5 * k, ink);
}

fn line(d: &Draft, l: Lang) -> String {
    let start = &d.text[..d.text.floor_char_boundary(512.min(d.text.len()))];
    let first = start.lines().find(|line| !line.trim().is_empty()).unwrap_or_default();
    if first.is_empty() && !d.attachments.is_empty() {
        l.t(L::Attachments).into()
    } else {
        first.to_string()
    }
}

struct Item<'a> {
    id: SessionId,
    item: &'a QueueItem,
    index: usize,
    busy: bool,
    hot: bool,
    controls: Controls<'a>,
    truncated: &'a mut bool,
    steer: Option<&'a (ConnectionId, NativeId)>,
    text: &'a str,
    flight: Option<&'a crate::transcript::Flight>,
}

fn row<B: TextBackend>(ui: &mut Ui<'_, B>, surface: &mut Surface, r: Rect, data: Item<'_>) -> Option<usize> {
    let Item { id, item, index, busy, hot, steer, text, flight, controls, truncated } = data;
    let (p, k, l) = (ui.palette, ui.scale, Lang(ui.russian));
    let key = item.message.clone();
    let name = format!("{} · {text}", index + 1);
    let act = if r.w < 280. * k { 25. * k } else { 29. * k };
    let y = r.y + r.h / 2.;
    if let Some(hover) = surface.feedback.hover(ui, r, hot) {
        ui.gfx.dl.round_rect(r.inset(0., k), hover, 6. * k);
    }
    let ink = if hot { p.text } else { p.secondary };
    let grip = Rect::new(r.x, r.y, act - 2. * k, r.h);
    for a in [-2., 2.] {
        for b in [-4., 0., 4.] {
            ui.gfx.dl.circle(Rect::new(grip.x + grip.w / 2. + (a - 1.) * k, y + (b - 1.) * k, 2. * k, 2. * k), if hot { ink } else { p.decoration });
        }
    }
    if !busy {
        let drag = ui.say("Drag to reorder · Alt+↑/↓", "Перетащите для перемещения · Alt+↑/↓");
        if let Some(n) = surface.put(grip, Action::QueueHandle(id, key.clone()), Role::Button, &format!("{drag} · {name}")) {
            n.show_help = true;
            n.help = Some(drag.into());
        }
    }
    let mut right = r.right() - 2. * k;
    let mut button = || {
        right -= act;
        Rect::new(right, r.y, act, r.h)
    };
    let remove = button();
    let edit = button();
    let now = steer.map(|_| button());
    let files = if item.draft.attachments.is_empty() {
        None
    } else {
        right -= 39. * k;
        Some(Rect::new(right, r.y, 39. * k, r.h))
    };
    let index_w = if right - grip.right() >= 78. * k { 20. * k } else { 0. };
    if index_w > 0. {
        paint::center(ui, Rect::new(grip.right(), r.y, index_w, r.h), &(index + 1).to_string(), Style::Caption, p.secondary);
    }
    let label = Rect::new(grip.right() + k + index_w, r.y, (right - grip.right() - index_w - 3. * k).max(0.), r.h);
    *truncated = item.draft.text != text || ui.measure(text, Style::Control) > label.w;
    if !busy {
        let area = Rect::new(grip.right(), r.y, (edit.right() - grip.right()).max(0.), r.h);
        let edit_action = Action::Queue(id, key.clone(), QueueAction::Edit);
        let editing = ui.hovered(area) && !files.is_some_and(|rect| ui.hovered(rect)) && !now.is_some_and(|rect| ui.hovered(rect));
        controls.highlight(ui, edit, &edit_action, editing);
        if let Some(node) = surface.put(area, edit_action, Role::Button, &format!("{} · {name}", l.t(L::QueueEdit))) {
            node.show_help = true;
            node.help = Some(ui.say("Edit · Alt+↑/↓ to move · Delete to remove", "Изменить · Alt+↑/↓ — переместить · Delete — удалить").into());
        }
        if let Some(files) = files {
            clip(ui, surface, id, item, files)
        }
        if let (Some(b), Some((conn, turn))) = (now, steer) {
            let help = ui.say("Send now · Steer the active turn without stopping it", "Отправить сейчас · Уточнить текущий ход без остановки");
            let action = Action::Queue(id, key.clone(), QueueAction::Steer(*conn, turn.clone()));
            controls.highlight(ui, b, &action, ui.hovered(b));
            if let Some(node) = surface.put(b, action, Role::Button, help) {
                node.show_help = true;
                node.help = Some(help.into());
            }
            let xy = |(dx, dy): (f32, f32)| (b.x + b.w / 2. + dx * k, y + dy * k);
            ui.gfx.dl.polyline(&[(-5., 5.), (5., -5.)].map(xy), 1.7 * k, p.blue);
            ui.gfx.dl.polyline(&[(-4., -5.), (5., -5.), (5., 4.)].map(xy), 1.7 * k, p.blue);
        }
        let x = edit.x + edit.w / 2.;
        ui.gfx.dl.polyline(&[(-5.5, 5.5), (-4.5, 2.), (3.5, -6.), (6., -3.5), (-2., 4.5), (-5.5, 5.5)].map(|(dx, dy)| (x + dx * k, y + dy * k)), 1.3 * k, ink);
        let help = l.t(L::QueueRemove);
        let action = Action::Queue(id, key, QueueAction::Remove);
        controls.highlight(ui, remove, &action, ui.hovered(remove));
        if let Some(node) = surface.put(remove, action, Role::Button, &format!("{help} · {name}")) {
            node.show_help = true;
            node.help = Some(help.into());
        }
        let x = remove.x + remove.w / 2.;
        for dy in [-4.5, 4.5] {
            ui.gfx.dl.polyline(&[(x - 4.5 * k, y - dy * k), (x + 4.5 * k, y + dy * k)], 1.5 * k, if ui.hovered(remove) { p.red } else { ink });
        }
    }
    if label.w > 1. {
        let first = ui.gfx.dl.instances.len();
        let ellipsis = *truncated && ui.measure(text, Style::Control) > label.w;
        if ellipsis {
            let width = ui.measure("…", Style::Control);
            let len = ui.gfx.hit(text, ui.style(Style::Control), (label.w - width).max(0.)).min(text.len());
            let mut end = text.floor_char_boundary(len);
            while end > 0 && ui.measure(&text[..end], Style::Control) + width > label.w {
                end = text.floor_char_boundary(end - 1)
            }
            ui.label(label, &format!("{}…", &text[..end]), Style::Control, p.text);
        } else {
            ui.label(label, text, Style::Control, p.text);
        }
        if let Some(f) = flight {
            let text_area = Rect::new(label.x, label.y + (label.h - ui.line_height(Style::Control)) * 0.5, label.w, label.h);
            f.show(ui, first..ui.gfx.dl.instances.len(), text_area);
            return Some(first);
        }
    }
    None
}

pub(in crate::app) fn draw<B: TextBackend>(ui: &mut Ui<'_, B>, surface: &mut Surface, c: &mut Chat, ctx: Context<'_>, r: Rect) -> f32 {
    let r = claude_panel::draw(ui, surface, c, ctx.focus, ctx.ime, r);
    let (p, k, l) = (ui.palette, ui.scale, Lang(ui.russian));
    let id = c.meta.id;
    let q = &mut c.outbox;
    let count = q.state.items.len();
    if let Some((_, _, until, _)) = &q.removed {
        if *until <= ui.now {
            q.removed = None
        } else {
            ui.wake_in(*until - ui.now)
        }
    }
    if q.editing.is_some() {
        return editor(ui, surface, c, ctx, r);
    }
    let header = 28. * k;
    let h = 34. * k;
    let shown = count > 0 || q.removed.is_some();
    let previous = q.visible;
    let reserve = if c.editor.expanded { 24. } else { 94. } * k;
    q.visible = if q.collapsed { 0 } else { (((r.h - header - reserve) / h).round() as usize).clamp(1, 3).min(count) };
    q.scroll.layout(count as f32 * h, q.visible.max(1) as f32 * h);
    if let Some(position) = q.reveal.as_ref().and_then(|key| q.state.items.iter().position(|i| &i.message == key)) {
        if q.visible > 0 {
            q.scroll.reveal(position as f32 * h, (position + 1) as f32 * h);
        }
        q.reveal = None;
    }
    let scrolling = q.scroll.moving();
    q.scroll.advance(ui);
    let scrolled = q.scroll.offset();
    let dragging = match ctx.capture {
        Some(Capture::Queue(s, key)) if *s == id => Some(key),
        _ => None,
    };
    if let Some((_, y)) = ui.pointer.filter(|&(x, y)| dragging.is_some() && q.area.contains(x, y)) {
        if y < q.area.y + 8. * k || y > q.area.bottom() - 8. * k {
            let deadline = q.drag_scroll.get_or_insert(ui.now + Duration::from_millis(330));
            if ui.now >= *deadline {
                *deadline = ui.now + Duration::from_millis(220);
                q.step(y > q.area.bottom() - 8. * k);
            }
            if let Some(deadline) = q.drag_scroll {
                ui.wake_in(deadline.saturating_duration_since(ui.now))
            }
        } else {
            q.drag_scroll = None
        }
    } else {
        q.drag_scroll = None
    }
    let target = if shown { header + q.visible as f32 * h + 24. * k } else { 0. };
    let animate = q.motion.initialized && !c.streams.get(&Scope::Foreground).is_some_and(|s| s.view.flights.iter().any(|f| f.queued));
    let height = q.motion.height.step(ui, target, 160, animate);
    q.motion.initialized = true;
    if !shown && height == 0. {
        q.motion.rows.clear();
        q.area = Rect::default();
        return r.bottom();
    }
    let top = (r.bottom() - height).max(r.y);
    let edge = (top - 6. * k).max(r.y);
    let bounds = Rect::new(r.x, top, r.w, (r.bottom() - top - 8. * k).max(0.));
    if bounds.h > 0. {
        ui.gfx.dl.round_rect(bounds, p.input, 10. * k);
        ui.gfx.dl.outline(bounds, p.outline, 10. * k, k);
    }
    let r = bounds.inset(8. * k, (8. * k).min(bounds.h * 0.5));
    let y = r.y;
    q.area = Rect::new(r.x, y + header, r.w, h * q.visible as f32);
    let start = ui.gfx.dl.instances.len();
    let before = surface.clip;
    let visible = Rect::new(r.x, y, r.w, (r.bottom() - y).max(0.));
    surface.clip(Some(before.map_or(visible, |clip| overlap(clip, visible))));
    let controls = Controls {
        pressed: match ctx.capture {
            Some(Capture::OverlayButton(action)) => Some(action),
            _ => None,
        },
        focus: ctx.focus,
    };
    if shown {
        heading_row(ui, surface, c, &ctx, Rect::new(r.x, y, r.w, header), controls)
    }
    let q = &mut c.outbox;
    let drop = ui.pointer.and_then(|(x, y)| q.drop_index(x, y)).filter(|_| dragging.is_some());
    let first = (scrolled / h) as usize;
    let last = if q.visible == 0 { first } else { (((scrolled + q.area.h) / h).ceil() as usize).min(count) };
    let items = &q.state.items[first..last];
    q.motion.sync(items, &q.state.items, scrolling || previous == q.visible && scrolled != q.motion.scrolled);
    q.motion.scrolled = scrolled;
    let list = ui.gfx.dl.instances.len();
    let clip = surface.clip;
    surface.clip(Some(clip.map_or(q.area, |clip| overlap(clip, q.area))));
    for track in &mut q.motion.rows {
        let pos = items.iter().position(|i| i.message == track.message);
        let opacity = track.opacity.step(ui, if pos.is_some() { 1. } else { 0. }, 130, animate);
        if let Some(i) = pos {
            track.last = (first + i) as f32;
        }
        let at = track.position.step(ui, track.last, 160, opacity > 0. && pos.is_some() && previous > 0);
        let sy = q.area.y + at * h - scrolled;
        let start = ui.gfx.dl.instances.len();
        if let Some(i) = pos {
            let item = &items[i];
            track.line = line(&item.draft, l);
            let bounds = Rect::new(r.x, sy, r.w, h);
            let focused = matches!(ctx.focus,Some(Action::Queue(s,key,_)|Action::QueueHandle(s,key)|Action::QueueFiles(s,key)) if *s==id && key==&item.message);
            let hot = focused || ui.hovered(bounds) || dragging == Some(&item.message);
            if dragging == Some(&item.message) {
                ui.gfx.dl.round_rect(bounds.inset(k, k), p.drop, 6. * k)
            }
            let flight = c.streams.get(&Scope::Foreground).and_then(|s| s.view.flights.iter().find(|f| f.queued && f.message == item.message));
            let flying = row(ui, surface, bounds, Item { controls, truncated: &mut track.truncated, flight, id, item, index: first + i, busy: q.state.busy, hot, steer: ctx.steer.as_ref(), text: &track.line });
            if let Some(first) = flying {
                if let Some(s) = c.streams.get_mut(&Scope::Foreground) {
                    s.view.airborne.extend(ui.gfx.dl.instances.drain(first..));
                }
            }
        }
        if opacity < 1. {
            ui.gfx.dl.shift(start, (1. - opacity) * 7. * k, 0.);
            ui.gfx.dl.fade(start, opacity);
        }
    }
    surface.clip(clip);
    ui.gfx.dl.confine(list, q.area);
    if let Some(index) = drop {
        let after = dragging.and_then(|key| q.state.items.iter().position(|i| i.message == *key)).is_some_and(|i| i < index);
        let y = q.area.y + (index + usize::from(after)) as f32 * h - scrolled;
        ui.gfx.dl.round_rect(Rect::new(r.x, y - k, r.w, 2. * k), p.accent, k);
    }
    ui.gfx.dl.confine(start, visible);
    surface.clip(before);
    edge
}
