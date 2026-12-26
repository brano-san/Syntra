use super::*;

#[derive(Clone, Copy)]
enum Icon {
    Folder,
    Desktop,
    Terminal,
    Branch,
    Model(ProviderKind),
    Effort,
    Shield(bool),
}

fn draw_icon<B: TextBackend>(ui: &mut Ui<'_, B>, icon: Icon, x: f32, y: f32, color: Color) {
    let k = ui.scale;
    let dl = &mut ui.gfx.dl;
    let rect = |a, b, w, h| Rect::new(x + a * k, y + b * k, w * k, h * k);
    let pt = |(a, b): (f32, f32)| (x + a * k, y + b * k);
    let stroke = 1.3 * k;
    match icon {
        Icon::Folder => {
            dl.polyline(&[(-6.5, 4.), (-6.5, -4.5), (-5.5, -5.5), (-2., -5.5), (0., -3.5), (5.5, -3.5), (6.5, -2.5), (6.5, 4.), (5.5, 5.), (-5.5, 5.), (-6.5, 4.)].map(pt), stroke, color);
            dl.rect(rect(-6., -1.6, 12., 1.1), color);
        }
        Icon::Desktop => {
            dl.outline(rect(-7., -6., 14., 10.5), color, 2. * k, stroke);
            dl.rect(rect(-0.75, 4., 1.5, 2.), color);
            dl.round_rect(rect(-3.5, 5.5, 7., 1.35), color, k * 0.6)
        }
        Icon::Branch => {
            dl.rect(rect(-4.7, -6., 1.4, 8.), color);
            dl.polyline(&[(-4., 2.), (2., -0.5), (4., -2.5)].map(pt), stroke, color);
            dl.ring(rect(-6.5, 1.5, 5., 5.), color, stroke);
            dl.ring(rect(1.5, -6.5, 5., 5.), color, stroke);
        }
        Icon::Terminal | Icon::Model(ProviderKind::Codex) => {
            if matches!(icon, Icon::Terminal) {
                dl.outline(rect(-7.5, -6., 15., 12.), color, 2. * k, stroke);
            } else {
                dl.polyline(&[(0., -7.), (6.5, -3.5), (6.5, 3.5), (0., 7.), (-6.5, 3.5), (-6.5, -3.5), (0., -7.)].map(pt), stroke, color)
            }
            dl.chevron((x - 2. * k, y), 4.5 * k, 0., stroke, color);
            dl.rect(rect(0., 1.5, 3.5, 1.25), color)
        }
        Icon::Model(ProviderKind::Claude) => {
            for i in 0..6 {
                let (s, c) = (i as f32 * std::f32::consts::FRAC_PI_6 + 0.17).sin_cos();
                dl.polyline(&[(-6.5 * c, -6.5 * s), (6.5 * c, 6.5 * s)].map(pt), 1.75 * k, color)
            }
        }
        Icon::Effort => {
            for i in 0..4 {
                let h = 3. + i as f32 * 3.;
                dl.round_rect(rect(-6.5 + i as f32 * 3.6, 6. - h, 2.1, h), color, k)
            }
        }
        Icon::Shield(_) => {
            dl.polyline(&[(0., -6.5), (5.5, -4.5), (5.5, 0.), (4., 3.5), (0., 6.5), (-4., 3.5), (-5.5, 0.), (-5.5, -4.5), (0., -6.5)].map(pt), stroke, color);
            dl.polyline(&[(-2.2, -0.5), (-0.6, 1.3), (2.5, -2.)].map(pt), stroke, color)
        }
    }
}

pub(in super::super) fn provider<B: TextBackend>(ui: &mut Ui<'_, B>, kind: ProviderKind, x: f32, y: f32) {
    let p = ui.palette;
    draw_icon(ui, Icon::Model(kind), x, y, if kind == ProviderKind::Claude { p.accent } else { p.text })
}

struct Control {
    icon: Option<Icon>,
    label: String,
    name: String,
    action: Action,
    help: Option<String>,
    width: f32,
}

impl Control {
    fn measure<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, limit: f32) {
        let pad = 12. + if self.icon.is_some() { 20. } else { 0. } + if matches!(self.action, Action::Open(Panel::Select(..))) { 13. } else { 0. };
        self.width = (ui.measure(&self.label, Style::Control).ceil() + pad * ui.scale).min(limit)
    }

    fn draw<B: TextBackend>(self, ui: &mut Ui<'_, B>, surface: &mut Surface, popup: Option<&Popup>, r: Rect) {
        let k = ui.scale;
        let p = ui.palette;
        let locked = self.action == Action::Disabled;
        let pressed = matches!(&self.action,Action::Open(panel) if popup.is_some_and(|pop| &pop.kind==panel));
        let hover = surface.feedback.hover(ui, r, !locked && ui.hovered(r));
        if let Some(color) = if pressed { Some(p.pressed) } else { hover } {
            ui.gfx.dl.round_rect(r.inset(0., k), color, 6. * k)
        }
        let color = if matches!(self.icon, Some(Icon::Shield(true))) {
            p.amber
        } else if pressed || !locked && ui.hovered(r) || matches!(self.icon, Some(Icon::Model(_))) {
            p.text
        } else {
            p.secondary
        };
        let center = r.y + r.h / 2.;
        let mut text = r.inset(5. * k, 0.);
        if matches!(&self.action, Action::Open(Panel::Select(..))) && r.w > 36. * k {
            ui.gfx.dl.chevron((r.right() - 9. * k, center + k), 7. * k, 90., 1.25 * k, p.decoration);
            text.w -= 13. * k;
        }
        if let Some(icon) = self.icon.filter(|_| text.w > 34. * k || self.label.is_empty()) {
            draw_icon(ui, icon, if self.label.is_empty() { r.x + r.w / 2. } else { text.x + 7. * k }, center, color);
            text.x += 20. * k;
            text.w -= 20. * k;
        }
        if !self.label.is_empty() {
            let label = rows::middle(ui, &self.label, text.w, Style::Control);
            ui.label(text, &label, Style::Control, color);
        }
        if let Some(node) = surface.put(r, self.action, Role::Button, &self.name) {
            node.help = self.help
        }
    }
}

pub(super) struct Footer {
    left: Vec<Control>,
    right: Vec<Control>,
    split: bool,
    line: f32,
}

fn width(controls: &[Control]) -> f32 {
    controls.iter().map(|c| c.width).sum()
}

impl Footer {
    pub(super) fn new<B: TextBackend>(ui: &mut Ui<'_, B>, app: &App, c: &Chat, project: &str, branch: Option<&str>, r: Rect) -> Self {
        let models = models::catalogue(&app.setup, &c.meta);
        let l = Lang(ui.russian);
        let k = ui.scale;
        let id = c.meta.id;
        let applied = c.applied();
        let next = c.next_settings(models);
        let (model, effort) = app.model_names(c);
        let running = c.status.turn.as_ref().map(|_| models::names(l, models, applied));
        let pending = |current: fn(&(String, String)) -> &String, next: &String| running.as_ref().map(current).filter(|s| *s != next).map(String::as_str);
        let target = l.target(&c.meta.root.target);
        let permission = l.permission(next.permissions);
        let select = |sel, icon, key, label: String, value: &str, current: Option<&str>| {
            let locked = c.started && matches!(sel, Selector::Project | Selector::Target);
            let name = if sel == Selector::Model { format!("{} · {} · {value}", l.t(key), c.meta.provider.label()) } else { format!("{} · {value}", l.t(key)) };
            let help = if let Some(current) = current {
                Some(format!("{name}\n{}\n{} · {current}", l.t(L::Pending), l.t(L::Applied)))
            } else if locked {
                Some(format!("{name} · {}", l.t(L::Locked)))
            } else {
                None
            };
            Control { icon: Some(icon), label, name, help, action: if locked { Action::Disabled } else { Action::Open(Panel::Select(id, sel)) }, width: 0. }
        };
        let (env_icon, env) = match &c.meta.root.target {
            Target::Local => (Icon::Desktop, if r.w < 210. * k { l.t(L::LocalShort).into() } else { target.clone() }),
            Target::Wsl(w) => (Icon::Terminal, format!("WSL · {}", w.distro)),
        };
        let mut left = vec![select(Selector::Project, Icon::Folder, L::Project, project.into(), project, None), select(Selector::Target, env_icon, L::Target, env, &target, None)];
        let mut right = vec![
            select(Selector::Model, Icon::Model(c.meta.provider), L::Model, if model == l.t(L::DefaultModel) { c.meta.provider.label().into() } else { model.clone() }, &model, pending(|n| &n.0, &model)),
            select(Selector::Effort, Icon::Effort, L::Effort, effort.clone(), &effort, pending(|n| &n.1, &effort)),
            select(Selector::Permission, Icon::Shield(next.permissions == PermissionMode::Full), L::Permissions, permission.into(), permission, (applied.permissions != next.permissions).then_some(l.permission(applied.permissions))),
        ];
        if !app.settings.enabled(c.meta.provider) {
            let enable = ui.say("Enable a provider", "Включить провайдера");
            let name = if c.started { format!("{} · {enable}", c.meta.provider.label()) } else { enable.to_owned() };
            right = vec![Control { icon: None, label: name.clone(), name, action: Action::ManageProviders, help: Some(enable.into()), width: 0. }];
        }
        for control in left.iter_mut().chain(&mut right) {
            control.measure(ui, (r.w * 0.55).min(210. * k))
        }
        let gap = 12. * k;
        let split = width(&left) + width(&right) + gap > r.w && (r.h > 210. * k || !c.started);
        if !split && width(&left) + width(&right) > r.w {
            for item in left.iter_mut().chain(&mut right) {
                if matches!(item.icon, Some(Icon::Folder | Icon::Desktop | Icon::Shield(_))) {
                    item.width = 26. * k;
                    item.label.clear();
                } else {
                    item.icon = None;
                    item.measure(ui, r.w * 0.42)
                }
            }
        }
        if split && right.len() == 3 && width(&right) > r.w {
            if effort == l.t(L::ExtraHigh) {
                right[1].label = l.t(L::ExtraHighShort).into()
            }
            if effort == l.t(L::DefaultEffort) {
                right[1].label = l.t(L::Effort).into();
            }
            if next.permissions == PermissionMode::Ask && r.w < 290. * k {
                right[2].label = l.t(L::ShortAsk).into()
            }
            for ctrl in &mut right {
                ctrl.measure(ui, r.w * 0.48);
            }
            for i in (0..right.len()).rev() {
                if width(&right) <= r.w {
                    break;
                }
                if matches!(right[i].icon, Some(Icon::Shield(_))) {
                    continue;
                }
                right[i].icon = None;
                right[i].measure(ui, r.w * 0.48);
            }
        }
        if let Some(name) = branch.filter(|name| !name.is_empty()) {
            let mut item = Control { icon: Some(Icon::Branch), name: format!("{} · {name}", l.t(L::GitChanges)), label: name.to_owned(), action: Action::Open(Panel::Changes(c.meta.root.clone())), help: None, width: 0. };
            item.measure(ui, 156. * k);
            if width(&left) + item.width + if split { 0. } else { gap + width(&right) } <= r.w {
                left.push(item)
            }
        }
        let line = if r.h <= 210. * k { ui.line_height(Style::Control) + 3. * k } else { (ui.line_height(Style::Control) + 8. * k).max(28. * k) };
        Self { left, right, split, line }
    }

    pub(super) fn height(&self, k: f32) -> f32 {
        self.line * if self.split { 2. } else { 1. } + 9. * k
    }

    pub(super) fn draw<B: TextBackend>(self, ui: &mut Ui<'_, B>, surface: &mut Surface, popup: Option<&Popup>, input: Rect) {
        let left = width(&self.left);
        let right = width(&self.right);
        let ratio = if self.split { 1. } else { (input.w / (left + right)).min(1.) };
        let y = input.bottom() + 3. * ui.scale;
        for (items, total, align) in [(self.left, left, false), (self.right, right, true)] {
            let scale = ratio.min(input.w / total);
            let mut x = if align { input.right() - total * scale } else { input.x };
            let y = if align && self.split { y + self.line } else { y };
            for item in items {
                let zone = Rect::new(x, y, item.width * scale, self.line);
                item.draw(ui, surface, popup, zone);
                x = zone.right();
            }
        }
    }
}
