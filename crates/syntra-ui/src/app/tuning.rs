use super::*;
use Action as A;
mod icons;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct EffortMotion {
    field: u64,
    track: Rect,
    count: usize,
    settings: ProviderSettings,
    provider: Option<ProviderKind>,
    position: f32,
    target: f32,
    settle: Option<(Instant, f32)>,
    gesture: Option<Gesture>,
    buttons: [Tween; 3],
    enabled: Tween,
    pressed: Option<(usize, Instant)>,
}

struct Gesture {
    origin: f32,
    preview: usize,
    dragging: bool,
}

impl EffortMotion {
    pub(super) fn cancel(&mut self) {
        self.gesture = None;
    }

    pub(super) fn press_button(&mut self, i: usize) {
        self.pressed = Some((i, Instant::now()));
    }

    fn unit(&self, x: f32) -> f32 {
        ((x - self.track.x) / self.track.w).clamp(0., 1.)
    }

    pub(super) fn press(&mut self, x: f32) -> bool {
        if self.count < 2 {
            return false;
        }
        let preview = (self.unit(x) * (self.count - 1) as f32).round() as usize;
        self.gesture = Some(Gesture { origin: x, preview, dragging: false });
        true
    }

    fn drag(&mut self, x: f32) {
        let position = self.unit(x);
        let Some(g) = self.gesture.as_mut() else { return };
        g.dragging |= (x - g.origin).abs() >= self.track.h * 0.5;
        if !g.dragging {
            return;
        }
        self.position = position;
        self.settle = None;
        let ticks = position * (self.count - 1) as f32;
        let margin = (self.track.h * (self.count - 1) as f32 / self.track.w).min(0.12);
        if (ticks - g.preview as f32).abs() > 0.5 + margin {
            g.preview = ticks.round() as usize;
        }
    }

    fn frame(&mut self, field: u64, chat: &Chat, track: Rect, count: usize, selected: Option<usize>, (now, animate): (Instant, bool)) -> bool {
        let settings = &chat.meta.settings;
        let reset = self.field != field || self.track != track || self.count != count || self.provider != Some(chat.meta.provider) || self.settings.model != settings.model;
        if reset || self.settings != *settings {
            self.cancel();
            self.settings.clone_from(settings);
        }
        self.track = track;
        self.count = count;
        self.provider = Some(chat.meta.provider);
        self.field = field;
        if self.gesture.as_ref().is_some_and(|g| g.dragging) {
            return false;
        }
        let preview = self.gesture.as_ref().map(|g| g.preview).or(selected);
        let target = if count < 2 { 0.5 } else { preview.unwrap_or_default() as f32 / (count - 1) as f32 };
        if reset || !animate || preview.is_none() || self.position == target {
            self.position = target;
            self.target = target;
            self.settle = None;
            return false;
        }
        if self.settle.is_none() || self.target != target {
            self.settle = Some((now, self.position));
            self.target = target;
        }
        if let Some((start, from)) = self.settle {
            let t = now.saturating_duration_since(start).as_secs_f32() / 0.165;
            if t < 1. {
                self.position = from + (target - from) * (1. - (1. - t).powi(3));
                return true;
            }
        }
        self.position = target;
        self.settle = None;
        false
    }
}

impl App {
    pub(super) fn tuning_choices(&self, c: &Chat, catalogue: &[ModelInfo], next: &ProviderSettings) -> Vec<Item> {
        let id = c.meta.id;
        let l = self.lang();
        let model = models::selection(catalogue, next.model.as_deref()).filter(|_| !next.awaiting_catalog);
        let supported = model.is_some_and(|m| m.supports_fast);
        let fast = if supported { A::Pick(id, Choice::Fast(!next.fast)) } else { A::Disabled };
        let reset = if l.0 { "Восстановить настройки модели" } else { "Restore saved model defaults" };
        let name = self.model_names(c).0;
        let mut rows = vec![
            Item::new(l.t(L::FastUsage), fast).value(l.t(if next.fast && supported { L::On } else { L::Off })),
            Item::new(reset, A::Pick(id, Choice::ResetModel)),
            Item::new(name.strip_suffix(" · Fast").unwrap_or(&name), A::Open(Panel::Select(id, Selector::Model))),
        ];
        let Some(model) = model else { return rows };
        let default = model.default_effort.as_deref().filter(|v| !v.is_empty() && *v != "default");
        let current = next.effort.as_deref().filter(|v| *v != "default").or(default);
        let mut levels = Vec::new();
        for level in model.efforts.iter().map(String::as_str).chain(default) {
            if !level.is_empty() && level != "default" && !levels.contains(&level) {
                levels.push(level);
            }
        }
        if levels.is_empty() {
            return rows;
        }
        if default.is_none() && (levels.len() > 1 || c.meta.provider.is_opencode()) {
            let mut item = Item::new(l.t(L::DefaultEffort), A::Pick(id, Choice::Effort(None)));
            item.checked = Some(current.is_none());
            rows.push(item);
        }
        let single = levels.len() == 1 && !c.meta.provider.is_opencode();
        for level in levels {
            let choice = (Some(level) != default).then(|| level.to_owned());
            let mut item = Item::new(models::effort(l, level), A::Pick(id, Choice::Effort(choice)));
            item.checked = Some(current == Some(level) || current.is_none() && single);
            if Some(level) == default {
                item.detail = format!("{} · {}", l.t(L::DefaultEffort), item.name);
            }
            rows.push(item);
        }
        rows
    }

    pub(super) fn tuning_anchor(&self, id: SessionId) -> Rect {
        self.surface.hits.iter().find(|h| self.surface.actions[h.action].1 == A::Open(Panel::Select(id, Selector::Effort))).map_or(Rect::default(), |h| h.area)
    }

    pub(super) fn follow_tuning_anchor(&self, pop: &mut Popup, id: SessionId) {
        if pop.anchor == Rect::default() || self.splits.moved {
            let anchor = self.tuning_anchor(id);
            if anchor != Rect::default() {
                pop.anchor = anchor;
            }
        }
    }

    pub(super) fn tuning_back(&mut self) -> bool {
        let Some(Panel::Select(id, Selector::Model)) = self.popup.as_ref().map(|p| &p.kind) else { return false };
        if self.chats.get(id).is_some_and(|c| self.direct_model(c)) {
            return false;
        }
        self.tuning_page(*id, Selector::Effort);
        true
    }

    fn tuning_page(&mut self, id: SessionId, selector: Selector) {
        self.effort_motion = Default::default();
        self.hover = None;
        self.hover_id = None;
        let Some(mut pop) = self.popup.take() else { return };
        let Some(c) = self.chats.get(&id) else { return };
        let provider = c.meta.provider;
        if selector == Selector::Effort {
            pop.provider_scroll.entry(provider).or_insert(pop.scroll.offset());
        }
        pop.kind = Panel::Select(id, selector);
        pop.entries = self.entries(&pop);
        pop.selected = pop.entries.iter().position(|v| matches!(v.action, A::Open(Panel::Select(_, Selector::Model))) || v.checked == Some(true)).unwrap_or_default();
        let saved = pop.provider_scroll.get(&provider).copied();
        pop.scroll.jump(if selector == Selector::Model { saved.unwrap_or_default() } else { 0. });
        pop.reveal = saved.is_none();
        self.popup = Some(pop);
    }

    pub(super) fn tuning_action(&mut self, a: &A) -> bool {
        let Some(pop) = self.popup.as_ref() else { return false };
        let Panel::Select(id, page @ (Selector::Effort | Selector::Model)) = pop.kind else { return false };
        match a {
            A::Open(Panel::Select(session, target @ (Selector::Model | Selector::Effort))) if *session == id && page != *target => {
                self.tuning_page(id, *target);
            }
            A::Pick(session, choice @ (Choice::Effort(_) | Choice::ResetModel | Choice::Fast(_) | Choice::Model(..))) if *session == id => {
                let entries = self.entries(pop);
                let Some(index) = entries.iter().position(|i| i.action == *a) else { return true };
                self.choose(id, choice.clone());
                if page == Selector::Model && self.chats.get(&id).is_some_and(|c| self.direct_model(c)) {
                    self.popup = None;
                } else if page == Selector::Model {
                    self.tuning_page(id, Selector::Effort);
                } else {
                    self.refresh_choices();
                    if let Some(p) = &mut self.popup {
                        p.selected = index;
                    }
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn tuning_key(&mut self, key: Key) -> bool {
        use Key::*;
        if key == Backspace {
            return self.tuning_back();
        }
        let Some(pop) = self.popup.as_ref() else { return false };
        let Panel::Select(_, Selector::Effort) = pop.kind else { return false };
        if !matches!(key, Left | Right | Up | Down | Home | End) {
            return false;
        }
        self.tabbed = true;
        let levels: Vec<_> = pop.entries.iter().filter(|i| matches!(i.action, A::Pick(_, Choice::Effort(_)))).collect();
        let Some(last) = levels.len().checked_sub(1) else { return false };
        let current = levels.iter().position(|i| i.checked == Some(true)).unwrap_or_default();
        let index = match key {
            Home => 0,
            End => last,
            Left | Down => current.saturating_sub(1),
            _ => (current + 1).min(last),
        };
        self.effort_motion.cancel();
        let a = levels[index].action.clone();
        self.tuning_action(&a)
    }

    pub(super) fn drag_effort(&mut self, id: SessionId, x: f32) {
        if self.popup.as_ref().is_some_and(|p| p.kind == Panel::Select(id, Selector::Effort)) {
            self.effort_motion.drag(x);
        }
    }

    pub(super) fn release_effort(&mut self, id: SessionId, x: f32) {
        self.drag_effort(id, x);
        let motion = &mut self.effort_motion;
        let Some(g) = motion.gesture.take() else { return };
        let Some(pop) = self.popup.as_ref().filter(|p| p.kind == Panel::Select(id, Selector::Effort) && p.field == motion.field) else { return };
        let Some(chat) = self.chats.get(&id) else { return };
        if chat.meta.settings != motion.settings || Some(chat.meta.provider) != motion.provider {
            return;
        }
        let entries = self.entries(pop);
        if entries.len() != pop.entries.len() || !entries.iter().zip(&pop.entries).all(|(a, b)| a.action == b.action) {
            return;
        }
        if let Some(item) = entries.get(3 + g.preview) {
            self.tuning_action(&item.action);
        }
    }

    pub(super) fn draw_tuning<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, pop: &mut Popup, id: SessionId) {
        let Some(c) = self.chats.get(&id) else { return };
        let l = self.lang();
        let (p, k) = (ui.palette, ui.scale);
        let w = (292. * k).min((self.size.w - 12. * k).max(k));
        let h = 138. * k;
        self.follow_tuning_anchor(pop, id);
        let a = pop.anchor;
        let (x, y) = if a == Rect::default() { ((self.size.w - w) * 0.5, (self.size.h - h) * 0.5) } else { (a.x, if a.y >= self.size.h - a.bottom() { a.y - h - 4. * k } else { a.bottom() + 3. * k }) };
        let r = Rect::new(x.clamp(6. * k, (self.size.w - w - 6. * k).max(6. * k)), y.clamp(6. * k, (self.size.h - h - 6. * k).max(6. * k)), w, h);
        let sf = &mut self.surface;
        sf.hits.set_layer(3);
        sf.group(Role::Menu, l.t(L::Model), r, Region::Menu, pop.field);
        sf.put(self.size, A::Dismiss, Role::Pane, l.t(L::Close));
        sf.put(r, A::Disabled, Role::Pane, l.t(L::Model));
        ui.gfx.dl.shadow(r, p.shadow, 12. * k, 16. * k);
        ui.gfx.dl.round_rect(r, p.input, 12. * k);
        ui.gfx.dl.outline(r, p.border, 12. * k, k);
        let [fast, reset, model, levels @ ..] = pop.entries.as_slice() else {
            sf.button(ui, r.inset(8. * k, 48. * k), A::ManageProviders, l.t(L::EnableProvider), l.t(L::EnableProvider));
            return;
        };
        let enabled = fast.action != A::Disabled;
        let on = enabled && c.meta.settings.fast && models::supports_fast(models::chat_catalogue(&self.setup, c), &c.meta.settings);
        let motion = &mut self.effort_motion;
        let fresh = motion.field != pop.field || motion.provider != Some(c.meta.provider) || motion.settings.model != c.meta.settings.model;
        if fresh {
            motion.buttons = Default::default();
            motion.pressed = None;
        }
        let amount = if fresh { motion.enabled.step(ui, f32::from(on), 155, false) } else { motion.enabled.follow(ui, f32::from(on), 155) };
        let top = r.y + 8. * k;
        let b = Rect::new(r.x + 10. * k, top, 32. * k, 32. * k).snap();
        let clear = Rect::new(r.right() - 42. * k, top, 32. * k, 32. * k).snap();
        let row = Rect::new(r.x + 10. * k, r.y + 42. * k, w - 20. * k, 30. * k);
        for (i, (rect, item)) in [(b, fast), (clear, reset), (row, model)].into_iter().enumerate() {
            if i == 0 && !enabled && !matches!(c.meta.provider, ProviderKind::Claude | ProviderKind::Codex) {
                continue;
            }
            let hot = item.action != A::Disabled && ui.hovered(rect) && motion.gesture.is_none();
            let hover = motion.buttons[i].follow(ui, f32::from(hot), 100);
            let press = motion.pressed.filter(|(button, _)| *button == i).map_or(0., |(_, t)| (1. - ui.now.saturating_duration_since(t).as_secs_f32() / 0.085).clamp(0., 1.));
            if press > 0. && ui.animate {
                ui.animate();
            }
            let pressed = if ui.animate { press } else { 0. };
            let background = if i == 0 { amount } else { 0. };
            let fill = navigation::mix(p.text, p.input, 0.86);
            if hover > 0. {
                ui.gfx.dl.round_rect(rect, fill.alpha((255. * hover) as u8), 8. * k);
            }
            if background > 0. {
                let tint = navigation::mix(p.accent, p.text, hover * 0.24);
                ui.gfx.dl.round_rect(rect, tint.alpha((255. * background) as u8), 8. * k);
                if hover > 0. {
                    ui.gfx.dl.outline(rect, p.text.alpha((80. * hover * background) as u8), 8. * k, k);
                }
            }
            if pressed > 0. {
                ui.gfx.dl.round_rect(rect, Color::rgb(0).alpha((55. * pressed) as u8), 8. * k);
            }
            if i < 2 {
                let icon = if background > 0.48 { p.on_accent } else { p.text };
                let opacity = if item.action == A::Disabled { 0.35 } else { 0.72 + 0.28 * hover.max(background) };
                icons::draw(ui, rect, i == 0, icon, opacity);
            }
            if i == pop.selected && self.tabbed {
                ui.gfx.dl.outline(rect, p.focus, 8. * k, 1.3 * k);
            }
            let name = if i == 2 { format!("{} · {}", ui.say("Choose model", "Выбрать модель"), item.name) } else { item.name.clone() };
            if let Some(n) = sf.put(rect, item.action.clone(), if i == 0 { Role::ToggleButton } else { Role::Button }, &name) {
                n.value.clone_from(&item.value);
                if i == 0 {
                    n.selected = Some(on);
                    n.show_help = true;
                    n.help = Some(
                        if enabled {
                            ui.say("Fast mode · Faster generation with higher usage", "Fast · Ускоренная генерация с повышенным расходом лимитов")
                        } else {
                            ui.say("Fast is unavailable for this model", "Fast недоступен для этой модели")
                        }
                        .into(),
                    );
                } else if i == 2 {
                    n.help = Some(ui.say("Choose model", "Выбрать модель").into());
                }
            }
        }
        let track = Rect::new(r.x + 24. * k, r.y + 89. * k, (w - 48. * k).max(k), 4. * k);
        let committed = levels.iter().position(|v| v.checked == Some(true));
        let motion = &mut self.effort_motion;
        if motion.frame(pop.field, c, track, levels.len(), committed, (ui.now, ui.animate)) {
            ui.animate();
        }
        let selected = motion.gesture.as_ref().map(|g| g.preview).or(committed);
        let effort = if c.meta.provider.is_opencode() { ui.say("Variant", "Вариант") } else { l.t(L::Effort) };
        let level = selected.map_or(effort, |i| levels[i].name.as_str());
        let title = Rect::new(b.right() + 2. * k, top, clear.x - b.right() - 4. * k, b.h);
        paint::center(ui, title, level, Style::Strong, if selected.is_some() { p.accent } else { p.secondary });
        let label = rows::middle(ui, &model.name, row.w - 30. * k, Style::Control);
        let width = ui.measure(&label, Style::Control);
        let left = row.x + (row.w - width - 16. * k) / 2.;
        ui.label(Rect::new(left, row.y, width + 2. * k, row.h), &label, Style::Control, p.text);
        ui.gfx.dl.chevron((left + width + 11. * k, row.y + 15. * k), 7. * k, 0., 1.4 * k, p.secondary);

        if levels.is_empty() {
            let text = if c.meta.provider.is_opencode() { ui.say("No variants available", "Нет доступных вариантов") } else { ui.say("No effort levels available", "Нет доступных уровней") };
            paint::center(ui, Rect::new(row.x, row.bottom(), row.w, 36. * k), text, Style::Control, p.secondary);
        } else {
            let step = track.w / (levels.len() - 1).max(1) as f32;
            let at = |i: usize| track.x + if levels.len() == 1 { track.w / 2. } else { i as f32 * step };
            ui.gfx.dl.round_rect(track, p.track, 2. * k);
            if selected.is_some() {
                ui.gfx.dl.round_rect(Rect::new(track.x, track.y, motion.position * track.w, track.h), p.accent, 2. * k);
            }
            for (i, item) in levels.iter().enumerate() {
                let x = at(i);
                let start = if i == 0 { row.x } else { x - step / 2. };
                let end = if i + 1 == levels.len() { row.right() } else { x + step / 2. };
                let hit = Rect::new(start, track.y - 14. * k, end - start, 32. * k);
                let dot = |radius: f32| Rect::new(x - radius * k, track.y + (2. - radius) * k, 2. * radius * k, 2. * radius * k);
                let emphasis = (1. - ((x - track.x) - motion.position * track.w).abs() / step).max(0.);
                ui.gfx.dl.circle(dot(4. + 2. * emphasis), if selected.is_some() && x <= track.x + motion.position * track.w { p.accent } else { p.decoration });
                if ui.hovered(hit) && motion.gesture.is_none() {
                    ui.gfx.dl.circle(dot(10.), p.accent.alpha(32));
                }
                let name = format!("{effort} · {}", item.name);
                if let Some(node) = sf.put(hit, item.action.clone(), Role::ToggleButton, &name) {
                    node.selected = Some(selected == Some(i));
                    if !item.detail.is_empty() {
                        node.show_help = true;
                        node.help = Some(item.detail.clone());
                    }
                }
            }
            if selected.is_some() {
                let x = track.x + motion.position * track.w;
                let dot = |radius: f32| Rect::new(x - radius * k, track.y + (2. - radius) * k, 2. * radius * k, 2. * radius * k);
                ui.gfx.dl.circle(dot(if motion.gesture.is_some() { 14. } else { 12. }), p.accent.alpha(46));
                ui.gfx.dl.circle(dot(8.), p.accent);
                ui.gfx.dl.circle(dot(4.), p.on_accent);
                if self.tabbed && pop.selected >= 3 {
                    ui.gfx.dl.outline(dot(11.), p.focus, 11. * k, 1.25 * k);
                }
            }
        }
        let status = if c.saving_settings > 0 {
            ui.say("Saving…", "Сохранение…")
        } else if c.save_failed {
            ui.say("Could not save · Restored", "Ошибка сохранения · Отменено")
        } else if matches!(self.setup.get(&(c.meta.provider, c.meta.root.target.clone(), c.meta.history.login)), Some(ProviderSetup::Checking)) {
            l.t(L::Checking)
        } else if c.meta.settings.awaiting_catalog || !models::chat_catalogue(&self.setup, c).is_empty() && !c.meta.settings.available(models::chat_catalogue(&self.setup, c)) {
            l.t(L::ChooseModel)
        } else if c.meta.provider.is_opencode() && c.status.turn.is_some() && (c.applied().model != c.meta.settings.model || c.applied().effort != c.meta.settings.effort) {
            ui.say("Applies next turn", "Применится со следующего хода")
        } else if !enabled && !matches!(c.meta.provider, ProviderKind::Claude | ProviderKind::Codex) {
            c.meta.provider.display_name()
        } else if !enabled {
            ui.say("Fast unavailable", "Fast недоступен")
        } else if on {
            ui.say("Fast on · Higher usage", "Fast включён · Повышенный расход")
        } else {
            ui.say("Fast off · Uses more when enabled", "Fast выключен · Расход ниже")
        };
        let note = Rect::new(row.x, r.bottom() - 29. * k, row.w, 24. * k);
        paint::center(ui, note, status, Style::Caption, if c.save_failed { p.red } else { p.secondary });
        sf.put(note, A::Disabled, Role::Status, status);
    }
}
