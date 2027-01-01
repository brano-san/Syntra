use super::*;

struct Slot {
    card: Card,
    bounds: Rect,
    position: Tween,
    opacity: Tween,
    active: bool,
}

#[derive(Default)]
pub(super) struct Stack {
    slots: Vec<Slot>,
}

impl Host {
    #[cfg(test)]
    pub(in crate::app) fn bounds(&self) -> Option<Rect> {
        self.stack.slots.iter().find(|s| s.active).map(|s| s.bounds)
    }

    pub(in crate::app) fn owns(&self, action: &Action) -> bool {
        self.slot(action).is_some()
    }

    fn slot(&self, action: &Action) -> Option<&Slot> {
        self.stack.slots.iter().find(|slot| slot.active && slot.card.accepts(action))
    }

    fn paint<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, surface: &mut Surface, cards: Vec<Card>, window: Rect, focused: Option<&Action>, pressed: Option<&Action>) {
        let t = &self.theme;
        let k = ui.scale;
        let margin = t.margin * k;
        let right = window.right() - margin;
        let width = (window.w - margin * 2.).min(t.width.min(t.max_width) * k);
        let x = right - width;
        let top = window.y + margin;
        let bottom = window.bottom() - margin;
        let editor = surface.tree.nodes.iter().filter(|n| n.role == Role::Edit && n.bounds.right() > x && n.bounds.bottom() > window.h * 0.5).map(|n| n.bounds).max_by(|a, b| a.bottom().total_cmp(&b.bottom()));
        let mut old = std::mem::take(&mut self.stack.slots);
        let mut cursor = bottom;
        let mut seen = HashSet::new();
        let held = pressed.is_some();
        let draw = |ui: &mut Ui<'_, B>, surface: &mut Surface, slot: &Slot, layout: &card::Layout, alpha: f32| {
            let state = card::State { group: identity(&slot.card.id) | 1 << 62, interactive: slot.active, focused, pressed };
            let first = ui.gfx.dl.instances.len();
            card::draw(ui, surface, &slot.card, slot.bounds, t, state, layout);
            ui.gfx.dl.fade(first, alpha);
        };
        surface.hits.set_layer(6);
        surface.clip(None);
        if held && old.iter().any(|slot| slot.active && pressed.is_some_and(|a| slot.card.accepts(a))) {
            for slot in old.iter().filter(|s| s.active) {
                let layout = card::measure(ui, &slot.card, slot.bounds.w, t);
                draw(ui, surface, slot, &layout, 1.);
            }
            self.stack.slots = old;
            surface.hits.set_layer(0);
            return;
        }
        for card in cards {
            if width <= 0. || !seen.insert(card.id.clone()) {
                continue;
            }
            if let Dismiss::Timed(until) = card.dismiss {
                if until <= ui.now {
                    continue;
                }
                ui.wake_in(until.saturating_duration_since(ui.now));
            }
            let layout = card::measure(ui, &card, width, t);
            if self.stack.slots.is_empty() {
                cursor -= (t.travel * k).min((bottom - top - layout.height).max(0.));
            }
            if let Some(editor) = editor.filter(|r| cursor > r.y && cursor - layout.height < r.bottom() + 48. * k) {
                let above = editor.y - t.gap * k;
                if above - layout.height >= top || !self.stack.slots.is_empty() {
                    cursor = above;
                }
            }
            if cursor - layout.height < top || bottom - layout.height < top {
                break;
            }
            let y = cursor - layout.height;
            cursor = y - k * t.gap;
            let mut slot = if let Some(i) = old.iter().position(|s| s.card.id == card.id) {
                let mut slot = old.swap_remove(i);
                slot.card = card;
                slot.active = true;
                slot
            } else {
                Slot { card, bounds: Rect::default(), position: Tween::at(y), opacity: Tween::default(), active: true }
            };
            let alpha = slot.opacity.follow(ui, 1., t.entry_ms);
            let py = slot.position.follow(ui, y, t.reflow_ms) + (1. - alpha) * t.travel * k;
            slot.bounds = Rect::new(x, py.round().clamp(top, bottom - layout.height), width, layout.height);
            draw(ui, surface, &slot, &layout, alpha);
            self.stack.slots.push(slot);
        }
        if ui.animate && !held {
            for mut slot in old {
                if self.stack.slots.len() >= 16 || seen.contains(&slot.card.id) {
                    continue;
                }
                let alpha = slot.opacity.follow(ui, 0., t.exit_ms);
                if alpha > 0. {
                    slot.active = false;
                    let layout = card::measure(ui, &slot.card, slot.bounds.w, t);
                    draw(ui, surface, &slot, &layout, alpha);
                    self.stack.slots.push(slot);
                }
            }
        }
        surface.hits.set_layer(0);
    }
}

impl App {
    fn copy_card(&mut self, now: Instant) -> Option<Card> {
        let (_, start) = self.copied?;
        let until = start + Duration::from_millis(1420);
        if now >= until {
            self.copied = None;
            return None;
        }
        let source = if let Some((id, scope, key)) = &self.copy_source {
            let stream = self.chats.get(id).filter(|c| &c.scope == scope).and_then(|c| c.streams.get(scope));
            let Some(mut bounds) = stream.and_then(|s| s.view.control_bounds(*key)) else {
                self.copied = None;
                return None;
            };
            bounds.x += stream.map_or(0., |s| s.shift);
            self.copied = Some((bounds, start));
            Source::Chat(*id)
        } else {
            Source::System
        };
        let mut card = Card::message(source, Level::Success, self.lang().t(L::Copied).into(), until);
        card.id = Id::Copy(identity(start));
        Some(card)
    }

    pub(in crate::app) fn draw_notifications<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>) {
        let muted = self.closing || self.done || self.gallery.visible() || self.popup.is_some() || self.overlay;
        let mut cards = self.notification_host.transient();
        if let Some(card) = self.copy_card(ui.now) {
            cards.insert(0, card);
        }
        if let Some(reminder) = self.reset_card(ui, !muted) {
            cards.push(reminder);
        }
        if !muted || self.restart_countdown_active() {
            for card in self.update_cards() {
                if card.source == Source::Syntra && self.restart_countdown_active() {
                    cards.insert(0, card);
                } else if !muted {
                    cards.push(card);
                }
            }
        }
        #[cfg(test)]
        cards.extend_from_slice(&self.notification_host.samples);
        let pressed = match &self.capture {
            Some(Capture::OverlayButton(a)) => Some(a.as_ref()),
            _ => None,
        };
        ui.pointer = self.pointer;
        let host = &mut self.notification_host;
        let focused = self.focused.as_ref();
        let was_focused = focused.is_some_and(|a| host.owns(a));
        host.paint(ui, &mut self.surface, cards, self.size, focused, pressed);
        let countdown_visible = host.stack.slots.iter().any(|slot| slot.active && slot.card.source == Source::Syntra && matches!(slot.card.dismiss, Dismiss::Locked));
        if was_focused && !focused.is_some_and(|a| host.owns(a)) {
            self.leave_notification();
        }
        if self.restart_countdown_active() && !countdown_visible {
            self.pause_update_timer();
        }
    }

    pub(in crate::app) fn leave_notification(&mut self) {
        self.focused = None;
        self.focus_node = None;
        if self.popup.is_some() {
            self.focus = Region::Menu;
        } else if let Some(id) = self.current().filter(|_| !self.gallery.visible() && !self.stats.open) {
            self.focus_field(Field::Composer(id));
        }
    }

    pub(in crate::app) fn notice_contains(&self, x: f32, y: f32) -> bool {
        self.notification_host.stack.slots.iter().any(|slot| slot.bounds.contains(x, y))
    }

    pub(in crate::app) fn notice_hit(&self, x: f32, y: f32) -> Option<Action> {
        let slot = self.notification_host.stack.slots.iter().rev().find(|slot| slot.bounds.contains(x, y))?;
        let (action, ..) = self.surface.at(x, y)?;
        (slot.active && slot.opacity.value() > 0. && slot.card.accepts(&action)).then_some(action)
    }

    pub(in crate::app) fn notice_key(&mut self, key: Key, mods: Mods, repeat: bool, cx: &mut dyn WindowCx) -> bool {
        let special = self.popup.is_some() || self.gallery.visible() || self.stats.open;
        if special && !mods.ctrl && !mods.alt && matches!(key, Key::F(6) | Key::Tab) {
            let mut buttons = self.surface.actions.iter().filter(|(_, action, _)| self.notification_host.owns(action)).collect::<Vec<_>>();
            if mods.shift {
                buttons.reverse();
            }
            let current = buttons.iter().position(|(_, a, _)| Some(a) == self.focused.as_ref());
            if current.is_none() && key == Key::Tab {
                return false;
            }
            if let Some((id, action, region)) = buttons.get(current.map_or(0, |idx| idx + 1)) {
                self.focused = Some(action.clone());
                self.focus = *region;
                self.focus_node = Some(*id);
                self.tabbed = true;
            } else if current.is_some() {
                self.leave_notification();
            } else {
                return false;
            }
            return true;
        }
        if mods != Mods::NONE {
            return false;
        }
        let Some(focused) = self.focused.as_ref() else { return false };
        let Some(slot) = self.notification_host.slot(focused) else { return false };
        let action = match key {
            Key::Escape => slot.card.dismiss.action(&slot.card.id),
            Key::Enter | Key::Space => Some(focused.clone()),
            _ => return false,
        };
        if let Some(action) = action.filter(|_| !repeat) {
            self.run(action, slot.bounds, cx);
        }
        true
    }

    pub(in crate::app) fn close_notification(&mut self, id: &Id) {
        let host = &mut self.notification_host;
        let Some(slot) = host.stack.slots.iter().find(|s| s.active && &s.card.id == id) else { return };
        let Dismiss::Timed(until) = slot.card.dismiss else { return };
        match id {
            Id::Copy(_) => self.copied = None,
            Id::Quota(_) => self.dismiss_reset(until),
            Id::Message(_) => {
                if host.toast.as_ref().is_some_and(|(text, t)| text == &slot.card.title && *t == until) {
                    host.toast = None;
                }
                host.failures.retain(|(session, title, t)| *t != until || title != &slot.card.title || session.map_or(Source::System, Source::Chat) != slot.card.source);
            }
            Id::Update(..) => {}
        }
    }
}
