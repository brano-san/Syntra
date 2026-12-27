use super::*;
use std::borrow::Cow;

#[derive(Clone, Copy)]
enum Icon {
    Folder(Option<u64>),
    Desktop,
    Terminal,
    Model(ProviderKind),
    Context(Option<f32>),
    Work(bool),
    Shield(bool),
}

fn draw_icon<B: TextBackend>(ui: &mut Ui<'_, B>, icon: Icon, x: f32, y: f32, color: Color) {
    let k = ui.scale;
    let dl = &mut ui.gfx.dl;
    let rect = |a, b, w, h| Rect::new(x + a * k, y + b * k, w * k, h * k);
    let pt = |(a, b): (f32, f32)| (x + a * k, y + b * k);
    let stroke = 1.3 * k;
    match icon {
        Icon::Folder(image) => {
            if image.is_some_and(|key| ui.gfx.image(key, rect(-8., -8., 16., 16.))) {
                return;
            }
            let dl = &mut ui.gfx.dl;
            dl.polyline(&[(-6.5, 4.), (-6.5, -4.5), (-5.5, -5.5), (-2., -5.5), (0., -3.5), (5.5, -3.5), (6.5, -2.5), (6.5, 4.), (5.5, 5.), (-5.5, 5.), (-6.5, 4.)].map(pt), stroke, color);
            dl.rect(rect(-6., -1.6, 12., 1.1), color);
        }
        Icon::Desktop => {
            dl.outline(rect(-7., -6., 14., 10.5), color, 2. * k, stroke);
            dl.rect(rect(-0.75, 4., 1.5, 2.), color);
            dl.round_rect(rect(-3.5, 5.5, 7., 1.35), color, k * 0.6)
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
        Icon::Context(fraction) => {
            dl.ring(rect(-6.5, -6.5, 13., 13.), ui.palette.decoration, stroke);
            if let Some(fraction) = fraction {
                if fraction > 0. {
                    let arc: [_; 25] = std::array::from_fn(|i| {
                        let (s, c) = (std::f32::consts::TAU * fraction * i as f32 / 24.).sin_cos();
                        pt((5.85 * s, -5.85 * c))
                    });
                    dl.polyline(&arc, 2. * k, color);
                }
            } else {
                dl.round_rect(rect(-3., -0.75, 6., 1.5), color, k * 0.6);
            }
        }
        Icon::Work(active) => {
            let dot = rect(-4., -4., 8., 8.);
            if active {
                dl.circle(dot, color)
            } else {
                dl.ring(dot, color, stroke)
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

struct Control<'a> {
    icon: Option<Icon>,
    label: Cow<'a, str>,
    name: String,
    action: Action,
    help: Option<String>,
    width: f32,
}

impl Control<'_> {
    fn context(id: SessionId, l: Lang, usage: Option<ContextUsage>) -> Self {
        let remaining = usage.and_then(ContextUsage::remaining);
        let label = match (remaining, usage) {
            (Some((_, percent)), _) => {
                let percent = format!("{percent:.1}");
                let percent = percent.trim_end_matches(".0");
                if l.0 {
                    format!("Свободно {percent}%")
                } else {
                    format!("{percent}% free")
                }
            }
            (_, Some(usage)) => {
                if l.0 {
                    format!("Контекст · {}", usage.used_tokens)
                } else {
                    format!("Context · {}", usage.used_tokens)
                }
            }
            _ => l.t(L::NoData).into(),
        };
        let name = format!("{} · {label}", l.t(L::SlashTokens));
        let icon = Some(Icon::Context(remaining.map(|(_, percent)| (percent / 100.) as f32)));
        Self { icon, label: label.into(), name: name.clone(), action: suggestions::Report::Context.open(id), help: Some(name), width: 0. }
    }

    fn measure<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, limit: f32) {
        let pad = 12. + if self.icon.is_some() { 20. } else { 0. } + if matches!(self.action, Action::Open(Panel::Select(..) | Panel::Workers(..))) { 13. } else { 0. };
        self.width = (ui.measure(&self.label, Style::Control).ceil() + pad * ui.scale).min(limit)
    }

    fn draw<B: TextBackend>(self, ui: &mut Ui<'_, B>, surface: &mut Surface, popup: Option<&Popup>, r: Rect) {
        let k = ui.scale;
        let p = ui.palette;
        let locked = self.action == Action::Disabled;
        let work = matches!(self.icon, Some(Icon::Work(_)));
        let pressed = matches!(&self.action,Action::Open(panel) if popup.is_some_and(|pop| &pop.kind==panel));
        let hover = surface.feedback.hover(ui, r, !locked && ui.hovered(r));
        if work {
            ui.gfx.dl.round_rect(r.inset(0., 2. * k), if pressed { p.pressed } else { hover.unwrap_or(p.input) }, r.h / 2.)
        } else if let Some(color) = if pressed { Some(p.pressed) } else { hover } {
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
        if !self.label.is_empty() && (work || matches!(&self.action, Action::Open(Panel::Select(..)))) && r.w > 36. * k {
            ui.gfx.dl.chevron((r.right() - 9. * k, center + k), 7. * k, if work { -90. } else { 90. }, 1.25 * k, p.decoration);
            text.w -= 13. * k;
        }
        if let Some(icon) = self.icon.filter(|_| text.w > 34. * k || self.label.is_empty()) {
            draw_icon(ui, icon, if self.label.is_empty() { r.x + r.w / 2. } else { text.x + 7. * k }, center, if matches!(icon, Icon::Work(true)) { p.green } else { color });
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

pub(super) struct Footer<'a> {
    left: Vec<Control<'a>>,
    right: Vec<Control<'a>>,
    split: bool,
    line: f32,
}

fn width(controls: &[Control]) -> f32 {
    controls.iter().map(|c| c.width).sum()
}

impl<'a> Footer<'a> {
    pub(super) fn new<B: TextBackend>(ui: &mut Ui<'_, B>, app: &App, c: &Chat, project: &'a str, r: Rect) -> Self {
        let models = models::catalogue(&app.setup, &c.meta);
        let l = Lang(ui.russian);
        let k = ui.scale;
        let id = c.meta.id;
        let applied = c.applied();
        let next = c.next_settings(models);
        let (model, effort) = app.model_names_for(c, models, &next);
        let running = c.status.turn.as_ref().map(|_| models::names(l, models, applied));
        let target = match &c.meta.root.target {
            Target::Local => Cow::Borrowed(l.t(L::Local)),
            t => Cow::Owned(l.target(t)),
        };
        let permission = l.permission(next.permissions);
        let select = |sel, icon, key, label: Cow<'a, str>, long: Option<&str>, current: Option<&str>| {
            let locked = c.scope != Scope::Foreground || c.started && matches!(sel, Selector::Project | Selector::Target);
            let value = long.unwrap_or(&label);
            let name = if sel == Selector::Effort && value != c.meta.provider.label() { [l.t(key), " · ", c.meta.provider.label(), " · ", value].concat() } else { [l.t(key), " · ", value].concat() };
            let help = if let Some(current) = current {
                Some([&name, "\n", l.t(L::Pending), "\n", l.t(L::Applied), " · ", current].concat())
            } else if c.scope != Scope::Foreground {
                Some([&name, " · ", ui.say("Read only", "Только чтение")].concat())
            } else if locked {
                Some([&name, " · ", l.t(L::Locked)].concat())
            } else {
                None
            };
            Control { icon: Some(icon), label, name, help, action: if locked { Action::Disabled } else { Action::Open(Panel::Select(id, sel)) }, width: 0. }
        };
        let (env_icon, env) = match &c.meta.root.target {
            Target::Local => (Icon::Desktop, if r.w < 280. * k { l.t(L::LocalShort).into() } else { target.clone() }),
            Target::Wsl(w) => (Icon::Terminal, format!("WSL · {}", w.distro).into()),
        };
        let mut left = vec![select(Selector::Project, Icon::Folder(app.icons.get(&c.meta.project).copied()), L::Project, project.into(), None, None), select(Selector::Target, env_icon, L::Target, env, Some(&target), None)];
        if !c.workers.all().is_empty() || c.scope != Scope::Foreground {
            let active = c.workers.active();
            let a = l.count(WorkerKind::Agent, active.agents);
            let t = l.count(WorkerKind::Task, active.tasks);
            let label = match active.indicator() {
                Some(Indicator::Agents(_)) => &a,
                Some(Indicator::Tasks(_)) => &t,
                None => l.t(L::Finished),
            };
            let name = format!("{a} · {t}");
            left.push(Control { icon: Some(Icon::Work(active.indicator().is_some())), label: label.to_owned().into(), name: name.clone(), action: Action::Open(Panel::Workers(id, None)), help: Some(name), width: 0. });
        }
        let combined = |name: &str, level: &str| {
            let name = if name == l.t(L::DefaultModel) { c.meta.provider.label() } else { name };
            if level == l.t(L::DefaultEffort) {
                name.to_string()
            } else {
                [name, " · ", level].concat()
            }
        };
        let value = combined(&model, &effort);
        let pending = running.map(|(name, level)| combined(&name, &level)).filter(|now| *now != value);
        let mut right = vec![
            select(Selector::Effort, Icon::Model(c.meta.provider), L::Model, value.into(), None, pending.as_deref()),
            select(Selector::Permission, Icon::Shield(next.permissions == PermissionMode::Full), L::Permissions, permission.into(), None, (applied.permissions != next.permissions).then_some(l.permission(applied.permissions))),
        ];
        if c.scope == Scope::Foreground && app.settings.enabled(c.meta.provider) {
            let usage = c.context_usage(models);
            let visible = match (c.meta.provider, app.settings.codex_ui.statusline.as_str()) {
                (ProviderKind::Codex, "context" | "all") => true,
                (ProviderKind::Codex, "auto") | (ProviderKind::Claude, _) => usage.is_some(),
                _ => false,
            };
            if visible {
                right.insert(1, Control::context(id, l, usage));
            }
        }
        if !app.settings.enabled(c.meta.provider) {
            let enable = ui.say("Enable a provider", "Включить провайдера");
            let name = if c.started { format!("{} · {enable}", c.meta.provider.label()) } else { enable.to_owned() };
            right = vec![Control { icon: None, label: name.clone().into(), name, action: Action::ManageProviders, help: Some(enable.into()), width: 0. }];
        }
        for control in left.iter_mut().chain(&mut right) {
            control.measure(ui, (r.w * 0.72).min(304. * k))
        }
        let gap = 12. * k;
        let compact = |item: &mut Control| {
            item.width = 30. * k;
            item.label = Cow::Borrowed("");
        };
        let permission = right.len() - 1;
        if width(&left) + width(&right) + gap > r.w && permission > 0 {
            if next.permissions == PermissionMode::Ask {
                right[permission].label = l.t(L::ShortAsk).into();
                right[permission].measure(ui, 148. * k);
            }
            if effort == l.t(L::ExtraHigh) {
                right[0].label = combined(&model, l.t(L::ExtraHighShort)).into();
                right[0].measure(ui, 304. * k);
            }
        }
        let split = width(&left) + width(&right) + gap > r.w && r.w < 430. * k && r.h > 210. * k;
        let excess = |left: &[Control], right: &[Control]| if split { width(left).max(width(right)) > r.w } else { width(left) + width(right) + gap > r.w };
        if excess(&left, &right) && (!split || width(&right) > r.w) && right.len() == 3 {
            compact(&mut right[1]);
        }
        if excess(&left, &right) && !split {
            compact(&mut left[1]);
        }
        if excess(&left, &right) && (!split || width(&left) > r.w) {
            compact(&mut left[0]);
        }
        if excess(&left, &right) && (!split || width(&right) > r.w) && permission > 0 {
            compact(&mut right[permission]);
        }
        if excess(&left, &right) && (!split || width(&left) > r.w) {
            compact(&mut left[1]);
        }
        if excess(&left, &right) && (!split || width(&right) > r.w) {
            right[0].width = (r.w - width(&right[1..]) - if split { 0. } else { width(&left) + gap }).max(30. * k);
            if right[0].width < 66. * k && right[0].icon.is_some() {
                compact(&mut right[0]);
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
