use super::*;
use crate::theme::NotificationTheme;
use crate::ui::symbols::Symbol;

mod layout;
#[cfg(test)]
mod tests;
use layout::Kind;
pub(super) use layout::Layout;

pub(super) struct State<'a> {
    pub group: u64,
    pub interactive: bool,
    pub focused: Option<&'a Action>,
    pub pressed: Option<&'a Action>,
}

fn at(r: Rect, local: Rect) -> Rect {
    Rect::new(r.x + local.x, r.y + local.y, local.w, local.h)
}

pub(super) fn measure<B: TextBackend>(ui: &mut Ui<'_, B>, card: &Card, width: f32, theme: &NotificationTheme) -> Layout {
    let palette = ui.palette;
    ui.palette = palette.notification();
    let layout = Layout::new(ui, card, width, theme);
    ui.palette = palette;
    layout
}

pub(super) fn draw<B: TextBackend>(ui: &mut Ui<'_, B>, sf: &mut Surface, card: &Card, r: Rect, theme: &NotificationTheme, state: State<'_>, layout: &Layout) {
    let palette = ui.palette;
    let p = palette.notification();
    ui.palette = p;
    let (parent, region) = (sf.parent, sf.region);
    if state.interactive {
        let role = if matches!(card.id, Id::Copy(_)) { Role::Pane } else { Role::Alert };
        sf.group(role, &card.title, r, Region::Title, state.group);
        if card.progress == Some(Progress::Indeterminate) && !matches!(card.dismiss, Dismiss::Locked) {
            if let Some(node) = sf.tree.nodes.last_mut() {
                node.value.clone_from(&card.body);
            }
        }
        sf.put(r, Action::Disabled, Role::Pane, "");
    }
    let radius = theme.radius * ui.scale;
    ui.gfx.dl.shadow(r, p.shadow, radius, theme.shadow * ui.scale);
    ui.gfx.dl.round_rect(r, p.raised, radius);
    ui.gfx.dl.outline(r, p.outline, radius, theme.border * ui.scale);
    icon(ui, card, at(r, layout.icon));
    layout.title.1.draw(ui, at(r, layout.title.0), p.text, false);
    if let Some(arrow) = layout.arrow {
        let area = at(r, arrow);
        let x = area.x + area.w * 0.5;
        let y = area.y + area.h * 0.5;
        let k = area.w / 14.;
        ui.gfx.dl.stroke_path(&[(x - 6. * k, y), (x + 5.5 * k, y)], 1.4 * k, p.secondary);
        ui.gfx.dl.stroke_path(&[(x + 1.5 * k, y - 4. * k), (x + 5.5 * k, y), (x + 1.5 * k, y + 4. * k)], 1.4 * k, p.secondary);
    }
    for badge in &layout.badges {
        let area = at(r, badge.area);
        let color = match badge.kind {
            Kind::Current => p.secondary,
            Kind::Latest => {
                ui.gfx.dl.round_rect(area, p.added, theme.control_radius * ui.scale);
                p.green
            }
            Kind::Environment => {
                ui.gfx.dl.round_rect(area, p.neutral, theme.control_radius * ui.scale);
                let side = ui.px(theme.badge_icon);
                let device = Rect::new(area.x + ui.px(theme.badge_padding), area.y + (area.h - side) * 0.5, side, side);
                monitor(ui, device);
                p.secondary
            }
        };
        badge.label.draw(ui, Rect::new(area.x + badge.inset, area.y, area.w - badge.inset, area.h), color, false);
        if state.interactive {
            if let Some(meta) = &card.metadata {
                let text = match badge.kind {
                    Kind::Current => &meta.current,
                    Kind::Latest => &meta.latest,
                    Kind::Environment => &meta.environment,
                };
                if let Some(label) = text {
                    read_only(sf, area, label);
                }
            }
        }
    }
    if let Some((area, text)) = &layout.body {
        text.draw(ui, at(r, *area), p.secondary, false);
        if state.interactive {
            if let Some(body) = &card.body {
                read_only(sf, at(r, *area), body);
            }
        }
    }
    if let (Some(area), Some(progress)) = (layout.progress, &card.progress) {
        let track = at(r, area);
        progress_bar(ui, theme, track, progress);
        if state.interactive {
            if let Some(node) = sf.put(track, Action::Disabled, Role::ProgressBar, &card.title) {
                node.enabled = true;
                node.read_only = true;
                node.value = Some(match progress {
                    Progress::Fraction(f) => format!("{:.0}%", f.clamp(0., 1.) * 100.),
                    Progress::Indeterminate => ui.say("In progress", "Выполняется").to_owned(),
                });
            }
        }
    }
    for b in &layout.controls {
        let action = &card.actions[b.index];
        let rect = at(r, b.area);
        let color = state.control(ui, sf, theme, rect, action);
        b.label.draw(ui, rect, color, true);
    }
    if let (Some(area), Some(action)) = (layout.close, card.dismiss.action(&card.id)) {
        let button = Button::new(ui.say("Close notification", "Закрыть уведомление"), action, Tone::Quiet);
        let rect = at(r, area);
        let color = state.control(ui, sf, theme, rect, &button);
        Symbol::Close.draw(&mut ui.gfx.dl, rect, theme.cross * ui.scale * (16. / 10.5), color);
    }
    sf.parent = parent;
    sf.region = region;
    ui.palette = palette;
}

fn read_only(sf: &mut Surface, r: Rect, label: &str) {
    if let Some(node) = sf.put(r, Action::Disabled, Role::Text, label) {
        node.enabled = true;
        node.read_only = true;
    }
}

impl State<'_> {
    fn control<B: TextBackend>(&self, ui: &mut Ui<'_, B>, sf: &mut Surface, theme: &NotificationTheme, r: Rect, button: &Button) -> Color {
        let p = ui.palette;
        let radius = theme.control_radius * ui.scale;
        let enabled = button.enabled && button.action != Action::Disabled;
        let hot = self.interactive && enabled && ui.hovered(r);
        let pressed = hot && self.pressed == Some(&button.action);
        let focus = self.interactive && enabled && self.focused == Some(&button.action);
        let hover = sf.feedback.hover(ui, r, hot);
        if self.interactive {
            sf.put(r, if enabled { button.action.clone() } else { Action::Disabled }, Role::Button, &button.label);
        }
        let ink = match button.tone {
            Tone::Primary => {
                ui.gfx.dl.round_rect(r, if enabled { p.accent } else { p.track }, radius);
                p.on_accent
            }
            Tone::Link if hot || hover.is_some() => p.text,
            Tone::Link => p.accent,
            Tone::Quiet if hot || focus => p.text,
            Tone::Quiet => p.secondary,
        };
        if pressed {
            ui.gfx.dl.round_rect(r, p.pressed, radius);
        } else if let Some(color) = hover.filter(|_| enabled) {
            let amount = if ui.animate { (color.0 >> 24) as f32 / 255. } else { 1. };
            ui.gfx.dl.round_rect(r, p.hover.alpha(((p.hover.0 >> 24) as f32 * amount).round() as u8), radius);
        }
        if focus {
            let gap = 2. * ui.scale;
            ui.gfx.dl.outline(r.inset(-gap, -gap), p.focus, radius + gap, 1.5 * ui.scale);
        }
        if enabled {
            ink
        } else {
            p.decoration
        }
    }
}

fn progress_bar<B: TextBackend>(ui: &mut Ui<'_, B>, theme: &NotificationTheme, track: Rect, progress: &Progress) {
    let p = ui.palette;
    let radius = track.h * 0.5;
    ui.gfx.dl.round_rect(track, p.track, radius);
    let fill = match progress {
        Progress::Fraction(f) => Rect { w: track.w * f.clamp(0., 1.), ..track },
        Progress::Indeterminate => {
            let phase = if ui.animate {
                ui.animate();
                let t = (ui.now_ms as f64 / theme.indeterminate_ms.max(1) as f64).rem_euclid(1.) as f32;
                (1. - (t * std::f32::consts::TAU).cos()) * 0.5
            } else {
                0.5
            };
            let w = track.w * 0.32;
            Rect { x: track.x + (track.w - w) * phase, w, ..track }
        }
    };
    if fill.w > 0. {
        ui.gfx.dl.round_rect(fill, p.accent, radius.min(fill.w * 0.5));
    }
}

fn monitor<B: TextBackend>(ui: &mut Ui<'_, B>, area: Rect) {
    let p = ui.palette;
    let k = area.w / 14.;
    let dl = &mut ui.gfx.dl;
    dl.outline(Rect::new(area.x, area.y + k, 14. * k, 9.5 * k), p.secondary, 2. * k, 1.2 * k);
    dl.rect(Rect::new(area.x + 6.35 * k, area.y + 10. * k, 1.3 * k, 2.5 * k), p.secondary);
    dl.round_rect(Rect::new(area.x + 4. * k, area.y + 12. * k, 6. * k, 1.25 * k), p.secondary, 0.6 * k);
}

fn icon<B: TextBackend>(ui: &mut Ui<'_, B>, card: &Card, area: Rect) {
    let p = ui.palette;
    let x = area.x + area.w * 0.5;
    let y = area.y + area.h * 0.5;
    let k = area.w / 22.;
    let pt = |(a, b): (f32, f32)| (x + a * k, y + b * k);
    let color = match card.severity {
        Level::Info if matches!(card.icon, Icon::Update) => p.accent,
        Level::Info => p.blue,
        Level::Success => p.green,
        Level::Warning => p.amber,
        Level::Error => p.red,
    };
    let dl = &mut ui.gfx.dl;
    match card.icon {
        Icon::Syntra => paint::brand(ui, area),
        Icon::Provider(kind) => {
            let scale = ui.scale;
            ui.scale = area.w / 16.;
            composer::provider(ui, kind, x, y);
            ui.scale = scale;
        }
        Icon::Update => {
            dl.stroke_path(&[(0., -9.), (0., 3.)].map(pt), 1.8 * k, color);
            dl.stroke_path(&[(-5., -2.), (0., 3.), (5., -2.)].map(pt), 1.8 * k, color);
            dl.stroke_path(&[(-9., 4.), (-9., 8.), (9., 8.), (9., 4.)].map(pt), 1.8 * k, color);
        }
        Icon::Info | Icon::Error | Icon::Success | Icon::Warning => {
            if matches!(card.icon, Icon::Warning) {
                dl.stroke_path(&[(0., -9.), (10., 8.), (-10., 8.), (0., -9.)].map(pt), 1.6 * k, color);
            } else {
                dl.ring(area.inset(k, k), color, 1.6 * k);
            }
            if matches!(card.icon, Icon::Success) {
                dl.stroke_path(&[(-4.5, 0.), (-1., 3.5), (5., -3.)].map(pt), 1.8 * k, color);
            } else {
                let direction = if matches!(card.icon, Icon::Info) { -1. } else { 1. };
                let base = if matches!(card.icon, Icon::Warning) { -2. } else { -4.5 };
                dl.stroke_path(&[(0., direction * base), (0., direction)].map(pt), 1.8 * k, color);
                dl.circle(Rect::new(x - k, y + (direction * 4. - 1.) * k, 2. * k, 2. * k), color);
            }
        }
    }
}
