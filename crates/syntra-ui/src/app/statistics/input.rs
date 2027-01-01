use super::*;

impl Dashboard {
    fn bar(&self, index: usize) -> (Rect, f32, f32) {
        if index == 0 {
            (self.track, self.scroll.offset(), self.scroll.max())
        } else {
            (self.tracks[index - 1], self.pan[index - 1].offset(), self.pan[index - 1].max())
        }
    }
    pub(super) fn thumb(&self, index: usize, k: f32) -> Rect {
        let (track, offset, max) = self.bar(index);
        let length = if index == 0 { track.h } else { track.w };
        if length <= 0. || max <= 0. {
            return Rect::default();
        }
        let size = (length * length / (length + max)).max(32. * k).min(length * 0.9);
        let at = (length - size) * offset / max;
        if index == 0 {
            Rect::new(track.x, track.y + at, track.w, size)
        } else {
            Rect::new(track.x + at, track.y, size, track.h)
        }
    }
    fn scrub(&mut self, x: f32, y: f32, k: f32) {
        let Some((index, grab)) = self.drag else { return };
        let (track, _, max) = self.bar(index);
        let thumb = self.thumb(index, k);
        let (at, travel) = if index == 0 { (y - track.y - grab, track.h - thumb.h) } else { (x - track.x - grab, track.w - thumb.w) };
        if travel <= 0. {
            return;
        }
        let offset = (at / travel).clamp(0., 1.) * max;
        if index == 0 {
            self.scroll.jump(offset);
        } else {
            self.pan[index - 1].jump(offset);
        }
    }
    pub(super) fn paint_bar<B: TextBackend>(&self, ui: &mut Ui<'_, B>, index: usize) {
        let (track, _, max) = self.bar(index);
        if max <= 0. {
            return;
        }
        let active = ui.hovered(track) || self.drag.is_some_and(|(i, _)| i == index);
        let thumb = self.thumb(index, ui.scale);
        let inset = if active { 0.19 } else { 0.32 };
        let bar = if index == 0 { thumb.inset(thumb.w * inset, 0.) } else { thumb.inset(0., thumb.h * inset) };
        ui.gfx.dl.round_rect(bar, if active { ui.palette.secondary } else { ui.palette.track }, bar.w.min(bar.h) * 0.5);
    }
}
impl App {
    pub(in crate::app) fn stats_event(&mut self, event: &Event, cx: &mut dyn WindowCx) -> bool {
        let d = &mut self.stats;
        let k = self.scale;
        match *event {
            Event::MouseDown { x, y, button: MouseButton::Left, .. } if d.area.contains(x, y) && self.capture.is_none() => {
                for i in 0..=d.tracks.len() {
                    let (track, _, max) = d.bar(i);
                    if max <= 0. || !track.contains(x, y) || y < d.track.y {
                        continue;
                    }
                    let thumb = d.thumb(i, k);
                    let grab = if i == 0 {
                        if thumb.contains(x, y) {
                            y - thumb.y
                        } else {
                            thumb.h / 2.
                        }
                    } else if thumb.contains(x, y) {
                        x - thumb.x
                    } else {
                        thumb.w / 2.
                    };
                    d.drag = Some((i, grab));
                    self.focused = None;
                    d.scrub(x, y, k);
                    cx.capture_pointer(true);
                    return true;
                }
                if d.calendar.clip.contains(x, y) && matches!(self.surface.at(x, y), Some((Action::Stats(Op::Day(_)), ..))) {
                    if let Some(i) = d.calendar.pick(x, y) {
                        self.stats_action(Op::Day(i), Rect::default(), cx);
                    }
                    return true;
                }
                false
            }
            Event::MouseMove { x, y, .. } if d.drag.is_some() => {
                d.scrub(x, y, k);
                true
            }
            Event::MouseUp { x, y, button: MouseButton::Left, .. } if d.drag.is_some() => {
                d.scrub(x, y, k);
                d.drag = None;
                cx.capture_pointer(false);
                true
            }
            Event::Focus(false) | Event::CaptureLost | Event::Visible(false) if d.drag.is_some() => {
                d.drag = None;
                cx.capture_pointer(false);
                false
            }
            Event::Wheel { x, y, dx, dy, mods, precise } if d.area.contains(x, y) => {
                let Some(wheel) = Wheel::new((dx, dy), precise, mods, self.wheel_step, k) else { return true };
                if let Some(i) = d.tables.iter().position(|t| t.contains(x, y)).filter(|&i| y >= d.track.y && d.pan[i].max() > 0. && wheel.sideways()) {
                    d.pan[i].wheel_across(wheel);
                } else {
                    d.scroll.wheel(wheel);
                }
                self.focused = None;
                true
            }
            Event::Text(_) | Event::Preedit(_) | Event::Files { .. } => true,
            Event::Key { key, mods, pressed: true, repeat } => {
                if d.drag.is_some() {
                    if key == Key::Escape {
                        d.drag = None;
                        cx.capture_pointer(false);
                    }
                    return true;
                }
                if repeat && matches!(key, Key::Escape | Key::Enter | Key::Space) {
                    return true;
                }
                let anchor = Rect::new(d.area.x + 20., d.area.y + 44., 100., 1.);
                match key {
                    Key::Escape => self.close_stats(),
                    Key::Char('f' | 'F') if mods.ctrl && !mods.alt => self.stats_action(Op::Menu(Menu::Search), anchor, cx),
                    Key::Char('k' | 'K') if mods.ctrl && !mods.alt => return false,
                    Key::Home | Key::End | Key::PageDown | Key::PageUp => {
                        self.focused = None;
                        match key {
                            Key::Home => d.scroll.jump(0.),
                            Key::End => d.scroll.jump_to_end(),
                            _ => {
                                d.scroll.page(key == Key::PageDown);
                            }
                        }
                    }
                    Key::Enter | Key::Space => {
                        if let Some((id, a, _)) = self.surface.actions.iter().find(|(_, a, r)| *r == Region::Document && self.focused.as_ref() == Some(a)) {
                            let bounds = self.surface.tree.nodes.iter().find(|n| n.id == *id).map_or(anchor, |n| n.bounds);
                            self.run(a.clone(), bounds, cx);
                        } else if self.focused.as_ref().is_some_and(|a| !matches!(a, Action::Stats(_))) {
                            return false;
                        }
                    }
                    Key::Tab | Key::Left | Key::Right | Key::Up | Key::Down => {
                        let back = mods.shift || matches!(key, Key::Left | Key::Up);
                        if key != Key::Tab {
                            if let Some(Action::Stats(Op::Day(i))) = self.focused {
                                let steps = if matches!(key, Key::Left | Key::Right) { 7 } else { 1 };
                                let last = d.report.as_ref().map_or(0, |r| r.days.len().saturating_sub(1));
                                let next = i.saturating_add_signed(if back { -steps } else { steps }).min(last);
                                self.focused = Some(Action::Stats(Op::Day(next)));
                                if let Some(bounds) = d.calendar.bounds(next) {
                                    let offset = (bounds.y - d.track.y).min(0.) + (bounds.bottom() - d.track.bottom()).max(0.);
                                    d.scroll.jump(d.scroll.offset() + offset);
                                }
                                return true;
                            }
                            if let Some(Action::Stats(Op::Plot(i))) = self.focused {
                                let last = d.report.as_ref().map_or(0, |r| chart::viewport(r, i == 0 && d.tracked).len().saturating_sub(1));
                                d.cursor[i] = d.cursor[i].saturating_add_signed(if back { -1 } else { 1 }).min(last);
                                return true;
                            }
                        }
                        let mut ops = Vec::new();
                        for (_, a, region) in &self.surface.actions {
                            if *region == Region::Document && matches!(a, Action::Stats(_) | Action::Reveal(..)) && (matches!(a, Action::Stats(Op::Day(_))) || !ops.contains(&a)) {
                                ops.push(a);
                            }
                        }
                        if !ops.is_empty() {
                            let pos = ops.iter().position(|a| Some(*a) == self.focused.as_ref());
                            let mut i = pos.unwrap_or(if back { 0 } else { ops.len() - 1 });
                            for _ in 0..ops.len() {
                                i = if back { (i + ops.len() - 1) % ops.len() } else { (i + 1) % ops.len() };
                                if !matches!((&self.focused, ops[i]), (Some(Action::Stats(Op::Day(_))), Action::Stats(Op::Day(_)))) {
                                    break;
                                }
                            }
                            self.focused = Some(ops[i].clone());
                        }
                    }
                    _ => {}
                }
                true
            }
            _ => false,
        }
    }
}
