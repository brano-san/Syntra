use super::*;

pub(super) fn turn<B: TextBackend>(ui: &mut Ui<'_, B>, motion: &mut Tween, open: bool) -> f32 {
    motion.follow(ui, f32::from(open), 150)
}

pub(super) fn arrow<B: TextBackend>(ui: &mut Ui<'_, B>, x: f32, y: f32, angle: f32) {
    let k = ui.scale;
    ui.gfx.dl.chevron((x, y), 7. * k, angle, 1.25 * k, ui.palette.decoration);
}

#[derive(Default)]
pub(super) struct Transitions(Vec<(Action, Tween)>);
impl Transitions {
    fn angle<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, action: &Action, open: bool) -> f32 {
        let i = if let Some(i) = self.0.iter().position(|(key, _)| key == action) {
            i
        } else if open {
            if self.0.len() == 32 {
                self.0.remove(0);
            }
            self.0.push((action.clone(), Tween::default()));
            self.0.len() - 1
        } else {
            return 90.;
        };
        let rotation = turn(ui, &mut self.0[i].1, open);
        if !open && rotation == 0. {
            self.0.swap_remove(i);
        }
        90. - 180. * rotation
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
        let angle = self.surface.disclosures.angle(ui, &action, open);
        let hit = self.attention.pressed.is_some_and(|(x, y)| area.contains(x, y));
        let focused = self.focused.as_ref() == Some(&action);
        let hover = ui.hovered(area);
        ui.gfx.dl.round_rect(area, p.input, 6. * k);
        self.surface.disclosure_fill(ui, area, open, hit, hover, focused);
        let offset = if icon { 22. * k } else { 0. };
        let bounds = Rect::new(area.x + 10. * k + offset, area.y, (area.w - 44. * k - offset).max(0.), area.h);
        ui.label(bounds, label, Style::Control, p.text);
        arrow(ui, area.right() - 18. * k, area.y + area.h * 0.5, angle);
        if let Some(node) = self.surface.put(area, action, Role::Button, label) {
            node.expanded = Some(open);
        }
    }
}

#[cfg(test)]
mod tests;
