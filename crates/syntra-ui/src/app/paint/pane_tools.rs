use super::*;

impl App {
    pub(in crate::app) fn pane_commands(&self) -> Vec<(L, Action)> {
        let mut commands = Vec::with_capacity(6);
        let id = self.current();
        if let Some(id) = id {
            commands.push((L::Find, Action::Open(Panel::Find(id))));
        }
        if self.layout.focus_history().len() > 1 {
            commands.push((if self.zoomed.is_some() { L::RestorePanes } else { L::ZoomPane }, Action::ZoomPane(self.layout.focused())));
        }
        if let Some(chat) = id.and_then(|id| self.chats.get(&id)).filter(|c| c.meta.project.0 != 0) {
            commands.push((L::GitChanges, Action::Open(Panel::Changes(chat.meta.root.clone()))));
        }
        commands.push((L::SplitRight, Action::Split(Side::Right)));
        commands.push((L::SplitDown, Action::Split(Side::Bottom)));
        if let Some(id) = id.filter(|id| self.chats[id].persisted) {
            commands.push((L::ChatActions, Action::Open(Panel::Chat(id))));
        }
        commands
    }

    pub(super) fn pane_toolbar<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, left: f32, right: f32) {
        let k = ui.scale;
        let size = 30. * k;
        let slots = ((right - left) / size).floor() as usize;
        if slots == 0 {
            return;
        }
        let mut actions = self.pane_commands();
        let count = actions.iter().take_while(|(l, _)| *l != L::SplitDown).count().min(slots - 1);
        actions.truncate(count);
        actions.push((L::ChatActions, Action::Open(Panel::PaneTools(self.layout.focused()))));
        let target = self.current().and_then(|id| self.chats.get(&id)).map(|chat| self.codex_tab_title(chat, self.lang()));
        for (index, (label, action)) in actions.into_iter().rev().enumerate() {
            let r = Rect::new(right - (index + 1) as f32 * size, 3. * k, size, size);
            let name = if label == L::ZoomPane { ui.say("Maximize active pane", "Развернуть активную панель") } else { self.lang().t(label) };
            let mut help = name.to_owned();
            if label != L::ChatActions {
                if let Some(hint) = self.pane_hint(if label == L::RestorePanes { L::ZoomPane } else { label }) {
                    help.push_str(" · ");
                    help.push_str(&hint);
                }
            }
            if self.layout.focus_history().len() > 1 {
                if let Some(title) = &target {
                    help.push_str(" · ");
                    help.push_str(title);
                }
            }
            self.surface.button(ui, r, action, name, "");
            if let Some(n) = self.surface.tree.nodes.last_mut() {
                n.help = Some(help);
            }
            let c = if ui.hovered(r) { ui.palette.text } else { ui.palette.secondary };
            let x = r.x + size / 2.;
            let y = r.y + size / 2.;
            let pt = |(a, b): (f32, f32)| (x + a * k, y + b * k);
            let dl = &mut ui.gfx.dl;
            let stroke = 1.35 * k;
            match label {
                L::Find => {
                    dl.ring(Rect::new(x - 6. * k, y - 6. * k, 10. * k, 10. * k), c, stroke);
                    dl.polyline(&[(2.5, 2.5), (6.5, 6.5)].map(pt), stroke, c)
                }
                L::SplitRight => {
                    dl.outline(r.inset(8. * k, 9. * k), c, 2. * k, stroke);
                    dl.polyline(&[(0., -5.), (0., 5.)].map(pt), stroke, c)
                }
                L::GitChanges => {
                    dl.polyline(&[(-6., -3.), (0., -3.), (-3., -3.), (-3., -6.), (-3., 0.)].map(pt), stroke, c);
                    dl.polyline(&[(0., 4.), (6., 4.)].map(pt), stroke, c);
                    dl.polyline(&[(-5., 6.), (6., -5.)].map(pt), stroke, c)
                }
                L::ZoomPane | L::RestorePanes => {
                    let (a, b) = if label == L::ZoomPane { (6., 2.) } else { (2., 6.) };
                    for u in [-1., 1.] {
                        for v in [-1., 1.] {
                            dl.polyline(&[(u * b, v * a), (u * a, v * a), (u * a, v * b)].map(pt), stroke, c);
                        }
                    }
                }
                _ => {
                    for dx in [-5., 0., 5.] {
                        dl.circle(Rect::new(x + (dx - 1.25) * k, y - 1.25 * k, 2.5 * k, 2.5 * k), c)
                    }
                }
            }
        }
    }

    pub(super) fn drop_overlay<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, id: SessionId, area: Rect) {
        let active = self.drop == Some(id);
        if active && self.drop_fade.as_ref().is_none_or(|(s, _)| *s != id) {
            self.drop_fade = Some((id, Default::default()));
        }
        let Some((_, fade)) = self.drop_fade.as_mut().filter(|(s, _)| *s == id) else { return };
        let alpha = fade.step(ui, f32::from(active), 140, true);
        if !active && alpha == 0. {
            self.drop_fade = None;
            return;
        }
        let k = ui.scale;
        let p = ui.palette;
        let first = ui.gfx.dl.instances.len();
        let r = area.inset(6. * k, 6. * k);
        if r.w < 60. * k || r.h < 40. * k {
            return;
        }
        ui.gfx.dl.round_rect(r, p.sidebar.alpha(212), 10. * k);
        ui.gfx.dl.outline(r, p.accent.alpha(175), 10. * k, 1.5 * k);
        let x = r.x + r.w / 2.;
        let y = r.y + r.h / 2.;
        if r.h > 100. * k {
            let points = [(5., -6.), (-3., 2.), (-5., 2.8), (-7., 2.), (-8., 0.), (-8., -2.), (-7., -4.), (3., -14.), (5., -15.), (8., -15.), (10., -13.), (10., -10.), (9., -8.), (-2., 3.), (-6., 5.), (-9., 4.), (-11., 2.), (-12., -1.), (-11., -5.), (-2., -14.)];
            ui.gfx.dl.polyline(&points.map(|(dx, dy)| (x + dx * k, y + (dy - 15.) * k)), 1.6 * k, p.accent);
        }
        let label = ui.say("Drop files here to attach", "Перетащите файлы сюда");
        let text = if ui.measure(label, Style::Control) > r.w - 8. * k { ui.say("Attach files", "Прикрепить") } else { label };
        center(ui, Rect::new(r.x, y, r.w, 24. * k), text, Style::Control, p.text);
        ui.gfx.dl.fade(first, alpha);
    }
}
