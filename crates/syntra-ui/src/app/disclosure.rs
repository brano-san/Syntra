use super::*;

pub(super) fn turn<B: TextBackend>(ui: &mut Ui<'_, B>, motion: &mut Tween, open: bool) -> f32 {
    motion.follow(ui, f32::from(open), 150)
}

pub(super) fn fold<B: TextBackend>(ui: &mut Ui<'_, B>, state: &mut Option<Tween>, open: bool) -> f32 {
    let target = if open { 90. } else { 0. };
    state.get_or_insert_with(|| Tween::at(target)).follow(ui, target, 150)
}

pub(super) fn arrow<B: TextBackend>(ui: &mut Ui<'_, B>, x: f32, y: f32, angle: f32) {
    let k = ui.scale;
    ui.gfx.dl.chevron((x, y), 7. * k, angle, 1.25 * k, ui.palette.decoration);
}

#[derive(Default)]
pub(super) struct Transitions {
    motions: Vec<(Action, Tween)>,
    pending: Option<(Action, Arrow)>,
}

pub(super) struct Arrow {
    pub center: (f32, f32),
    pub size: f32,
    pub stroke: f32,
    pub color: Color,
}

impl Arrow {
    fn draw<B: TextBackend>(&self, ui: &mut Ui<'_, B>, angle: f32) {
        ui.gfx.dl.chevron(self.center, self.size * ui.scale, angle, self.stroke * ui.scale, self.color);
    }
}

impl Transitions {
    pub(super) fn begin(&mut self) {
        self.pending = None;
    }

    pub(super) fn angle<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, action: &Action, target: f32) -> f32 {
        let i = if let Some(i) = self.motions.iter().position(|(key, _)| key == action) {
            i
        } else if target != 0. {
            if self.motions.len() == 32 {
                self.motions.remove(0);
            }
            self.motions.push((action.clone(), Tween::default()));
            self.motions.len() - 1
        } else {
            return 0.;
        };
        let angle = self.motions[i].1.follow(ui, target, 150);
        if target == 0. && angle == 0. {
            self.motions.swap_remove(i);
        }
        angle
    }

    pub(super) fn menu<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, action: &Action, open: bool, arrow: Arrow) {
        if open {
            self.pending = Some((action.clone(), arrow));
        } else {
            let angle = self.angle(ui, action, 0.);
            arrow.draw(ui, angle);
        }
    }

    pub(super) fn place<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, above: bool) {
        if let Some((action, arrow)) = self.pending.take() {
            let angle = self.angle(ui, &action, if above { -90. } else { 90. });
            arrow.draw(ui, angle);
        }
    }
}

impl Surface {
    pub(super) fn disclosure_fill<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, r: Rect, open: bool, pressed: bool, hovered: bool, keyboard: bool) {
        let k = ui.scale;
        let p = ui.palette;
        let fill = self.feedback.hover(ui, r, hovered);
        if let Some(color) = if pressed && (hovered || open) {
            Some(p.pressed)
        } else if open {
            Some(p.selected)
        } else {
            fill
        } {
            ui.gfx.dl.round_rect(r, color, 6. * k);
        }
        if keyboard {
            ui.gfx.dl.outline(r, p.focus, 6. * k, k);
        }
    }
}

impl App {
    pub(super) fn dropdown_button<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect, action: Action, label: &str, open: bool) {
        self.dropdown_icon_button(ui, area, action, label, open, false);
    }

    pub(super) fn dropdown_icon_button<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect, action: Action, label: &str, open: bool, icon: bool) {
        let k = ui.scale;
        let p = ui.palette;
        let hit = self.attention.pressed.is_some_and(|(x, y)| area.contains(x, y));
        let focused = self.focused.as_ref() == Some(&action);
        let hover = ui.hovered(area);
        ui.gfx.dl.round_rect(area, p.input, 6. * k);
        self.surface.disclosure_fill(ui, area, open, hit, hover, focused);
        let offset = if icon { 22. * k } else { 0. };
        let bounds = Rect::new(area.x + 10. * k + offset, area.y, (area.w - 44. * k - offset).max(0.), area.h);
        ui.label(bounds, label, Style::Control, p.text);
        let arrow = Arrow { center: (area.right() - 18. * k, area.y + area.h * 0.5), size: 7., stroke: 1.25, color: p.decoration };
        self.surface.disclosures.menu(ui, &action, open, arrow);
        if let Some(node) = self.surface.put(area, action, Role::Button, label) {
            node.expanded = Some(open);
        }
    }
}

#[cfg(test)]
mod tests;
